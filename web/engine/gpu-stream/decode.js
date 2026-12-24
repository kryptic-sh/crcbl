// `StreamReader`, `decodeStream`, and `decodeCommand` for `crcbl-webgpu`'s
// command stream.

import { ByteReader, StreamDecodeError } from './reader.js';
import {
  ACQUIRE_NEXT_FRAME_TAG,
  BEGIN_COMPUTE_PASS_TAG,
  BEGIN_DEBUG_LABEL_TAG,
  BEGIN_RENDER_PASS_TAG,
  BIND_COMPUTE_PIPELINE_TAG,
  BIND_GRAPHICS_PIPELINE_TAG,
  BIND_GROUP_TAG,
  BIND_INDEX_BUFFER_TAG,
  BUFFER_USAGE,
  CLEAR_BUFFER_TAG,
  COMPARE_OP,
  COPY_BUFFER_TO_BUFFER_TAG,
  COPY_BUFFER_TO_IMAGE_TAG,
  COPY_IMAGE_TO_BUFFER_TAG,
  COPY_IMAGE_TO_IMAGE_TAG,
  CREATE_BIND_GROUP_LAYOUT_TAG,
  CREATE_BIND_GROUP_TAG,
  CREATE_BUFFER_TAG,
  CREATE_COMMAND_ENCODER_TAG,
  CREATE_COMPUTE_PIPELINE_TAG,
  CREATE_GRAPHICS_PIPELINE_TAG,
  CREATE_IMAGE_TAG,
  CREATE_IMAGE_VIEW_TAG,
  CREATE_OFFSCREEN_SURFACE_TAG,
  CREATE_PIPELINE_LAYOUT_TAG,
  CREATE_QUERY_SET_TAG,
  CREATE_SAMPLER_TAG,
  CREATE_SHADER_MODULE_TAG,
  CREATE_SURFACE_TAG,
  CREATE_SWAPCHAIN_TAG,
  DESTROY_BIND_GROUP_LAYOUT_TAG,
  DESTROY_BIND_GROUP_TAG,
  DESTROY_BUFFER_TAG,
  DESTROY_COMMAND_BUFFER_TAG,
  DESTROY_COMPUTE_PIPELINE_TAG,
  DESTROY_GRAPHICS_PIPELINE_TAG,
  DESTROY_IMAGE_TAG,
  DESTROY_IMAGE_VIEW_TAG,
  DESTROY_PIPELINE_LAYOUT_TAG,
  DESTROY_QUERY_SET_TAG,
  DESTROY_READBACK_TAG,
  DESTROY_SAMPLER_TAG,
  DESTROY_SHADER_MODULE_TAG,
  DESTROY_SURFACE_TAG,
  DESTROY_SWAPCHAIN_TAG,
  DISPATCH_INDIRECT_TAG,
  DISPATCH_TAG,
  DRAW_INDEXED_INDIRECT_TAG,
  DRAW_INDEXED_TAG,
  DRAW_INDIRECT_TAG,
  DRAW_TAG,
  END_COMPUTE_PASS_TAG,
  END_DEBUG_LABEL_TAG,
  END_RENDER_PASS_TAG,
  ENUMERATE_ADAPTERS_TAG,
  FILTER_MODE,
  FINISH_TAG,
  IMAGE_FORMAT,
  IMAGE_TYPE,
  IMAGE_USAGE,
  IMAGE_VIEW_TYPE,
  INDEX_FORMAT,
  INSERT_DEBUG_MARKER_TAG,
  MEMORY_LOCATION,
  PIPELINE_BARRIER_TAG,
  POLL_READBACK_TAG,
  PRESENT_TAG,
  PUSH_CONSTANTS_TAG,
  QUERY_KIND,
  QUERY_RESULTS_TAG,
  RECONFIGURE_SWAPCHAIN_TAG,
  REQUEST_DEVICE_TAG,
  REQUEST_READBACK_TAG,
  RESET_QUERY_SET_TAG,
  RESOLVE_QUERY_SET_TAG,
  SAMPLER_ADDRESS_MODE,
  SET_SCISSOR_TAG,
  SET_STENCIL_REFERENCE_TAG,
  SET_VIEWPORT_TAG,
  SHADER_STAGES,
  STREAM_MAGIC,
  STREAM_VERSION,
  SUBMIT_TAG,
  SURFACE_CAPS_TAG,
  SWAPCHAIN_COMPOSITE_ALPHA,
  SWAPCHAIN_PRESENT_MODE,
  TAKE_ERROR_TAG,
  WRITE_BUFFER_TAG,
} from './tables.js';

// ── StreamReader ─────────────────────────────────────────────────────────────

/**
 * Decodes a buffer `crcbl_webgpu::StreamWriter` produced.
 *
 * Commands come out one at a time so a replayer can hold the sequence number of
 * the one it is executing: a WebGPU validation error names this decoder and not
 * the Rust that encoded the command, and the sequence is the only thing that
 * connects the two back up.
 */
export class StreamReader {
  /** @type {ByteReader} */
  #reader;
  /** @type {bigint} */
  #baseSequence;
  #decoded = 0n;
  /**
   * Set once a decode fails. Nothing is resumable after that: the cursor is
   * somewhere inside a command body and the next byte is not a tag.
   */
  #failed = false;

  /**
   * Opens a stream, checking its magic and version.
   *
   * The version check is not ceremony: the wasm and JavaScript halves ship as
   * separate artifacts and are cached independently, so a decoder meeting a
   * stream from a different build is reachable in a browser in a way it is not
   * in a single binary.
   *
   * @param {Uint8Array} bytes The whole buffer, header included.
   * @throws {StreamDecodeError} If the header is not this format's, or if there
   *   is not a whole header.
   */
  constructor(bytes) {
    this.#reader = new ByteReader(bytes);
    const magic = this.#reader.readBytes(STREAM_MAGIC.length);
    if (!STREAM_MAGIC.every((byte, at) => byte === magic[at])) {
      throw new StreamDecodeError(
        'BadMagic',
        'not a command stream: bad magic'
      );
    }
    const version = this.#reader.readU16();
    if (version !== STREAM_VERSION) {
      throw new StreamDecodeError(
        'UnsupportedVersion',
        `stream format version ${version}, expected ${STREAM_VERSION}`,
        { found: version, expected: STREAM_VERSION }
      );
    }
    this.#baseSequence = this.#reader.readU64();
  }

  /** The sequence number of the first command in this buffer. */
  get baseSequence() {
    return this.#baseSequence;
  }

  /**
   * The next command and the sequence number it carries, or `null` at the end
   * of the stream.
   *
   * Sequence numbers are positional — the nth command decoded is
   * `baseSequence + n` — which is why nothing per command is on the wire.
   *
   * Returns `null` forever after a throw: the cursor is then somewhere inside a
   * command body, so the next byte is not a tag and resuming would invent
   * commands out of a payload.
   *
   * @returns {{ sequence: bigint, command: object } | null}
   * @throws {StreamDecodeError} Anything the command body produces.
   */
  nextCommand() {
    if (this.#failed || this.#reader.isEmpty) return null;
    let command;
    try {
      command = decodeCommand(this.#reader);
    } catch (error) {
      this.#failed = true;
      throw error;
    }
    // Wrapping, because the base came off the wire: a buffer declaring
    // `u64::MAX` must not produce a sequence outside the range it is typed as.
    const sequence = BigInt.asUintN(64, this.#baseSequence + this.#decoded);
    this.#decoded += 1n;
    return { sequence, command };
  }
}

/**
 * Every command in a stream, in order.
 *
 * The convenience half of {@link StreamReader}, for a test or a dump that wants
 * the whole buffer at once. The sequence numbers are the reader's
 * `baseSequence` plus each command's index.
 *
 * @param {Uint8Array} bytes
 * @returns {object[]}
 * @throws {StreamDecodeError} The first error the stream produces; nothing
 *   after it is decoded.
 */
export function decodeStream(bytes) {
  const reader = new StreamReader(bytes);
  const commands = [];
  for (
    let next = reader.nextCommand();
    next !== null;
    next = reader.nextCommand()
  ) {
    commands.push(next.command);
  }
  return commands;
}

/**
 * One command body, dispatched on its tag.
 *
 * The tag comes first so this dispatches rather than trial-decodes, which is
 * what keeps "unknown command" and "malformed known command" distinguishable —
 * the two errors below.
 *
 * @param {ByteReader} r
 * @returns {object}
 */
function decodeCommand(r) {
  const tag = r.readU8();
  const command =
    decodeCreateResource(tag, r) ??
    decodeCreateBinding(tag, r) ??
    decodeCreatePipeline(tag, r) ??
    decodeDestroy(tag, r) ??
    decodeEncoder(tag, r) ??
    decodeRenderPass(tag, r) ??
    decodeDraw(tag, r) ??
    decodeCompute(tag, r) ??
    decodeCopy(tag, r) ??
    decodeQuery(tag, r) ??
    decodePresent(tag, r) ??
    decodeDevice(tag, r) ??
    decodeInstance(tag, r);
  if (command !== null) return command;
  throw new StreamDecodeError(
    'UnknownTag',
    `unknown command tag: 0x${tag.toString(16).padStart(2, '0')}`,
    { tag }
  );
}

/**
 * Resource-creation commands (buffers, surfaces, images, views, samplers, query sets).
 *
 * @param {number} tag
 * @param {ByteReader} r
 * @returns {object | null}
 */
function decodeCreateResource(tag, r) {
  switch (tag) {
    case CREATE_BUFFER_TAG:
      return {
        name: 'CreateBuffer',
        buffer: r.readHandle('CreateBuffer::buffer'),
        label: r.readOptString('BufferDesc::label'),
        size: r.readU64(),
        usage: r.readFlags('BufferDesc::usage', BUFFER_USAGE),
        memory: r.readEnum('BufferDesc::memory', MEMORY_LOCATION),
      };
    case CREATE_SURFACE_TAG:
      // `canvasId` is a key into the shell's own canvas registry, not a handle
      // and not a `GPUCanvasContext`: the shim assigned the number so that no
      // string has to cross the boundary. A `u32`, so it stays a number.
      return {
        name: 'CreateSurface',
        surface: r.readHandle('CreateSurface::surface'),
        canvasId: r.readU32(),
      };
    case CREATE_OFFSCREEN_SURFACE_TAG:
      // The whole body is the handle — no canvas key to resolve, and no extent
      // or format, which belong to the swapchain rather than the surface. The
      // replayer marks the id as offscreen so a later swapchain naming it builds
      // an owned ring of textures instead of configuring a canvas context.
      return {
        name: 'CreateOffscreenSurface',
        surface: r.readHandle('CreateOffscreenSurface::surface'),
      };
    case CREATE_IMAGE_TAG: {
      // Spelled out rather than built inline, for `Draw`'s reason: `mipLevels`
      // and `samples` are adjacent, identically typed and mean different
      // things, which is the pair a decoder most easily swaps.
      //
      // Both are carried verbatim, ZERO INCLUDED. Neither value is one a device
      // accepts, and neither is a malformed stream: every `u32` is a value the
      // wire form claims, so there is nothing here to refuse that a flag word
      // or an enum table would refuse. An invalid descriptor is a creation
      // failure, and those arrive through `Device::take_error` rather than out
      // of a decoder.
      const image = r.readHandle('CreateImage::image');
      const label = r.readOptString('ImageDesc::label');
      const imageType = r.readEnum('ImageDesc::image_type', IMAGE_TYPE);
      const extent = r.readExtent();
      const format = r.readEnum('ImageDesc::format', IMAGE_FORMAT);
      const mipLevels = r.readU32();
      const samples = r.readU32();
      return {
        name: 'CreateImage',
        image,
        label,
        imageType,
        extent,
        format,
        mipLevels,
        samples,
        usage: r.readFlags('ImageDesc::usage', IMAGE_USAGE),
      };
    }
    case CREATE_IMAGE_VIEW_TAG: {
      // Two handles, and they mean opposite things: `view` is the id the
      // replayer stores the new object at, `image` the id it looks the viewed
      // object up by. Spelled out so the two cannot be read in the other order.
      const view = r.readHandle('CreateImageView::view');
      const label = r.readOptString('ImageViewDesc::label');
      const image = r.readHandle('ImageViewDesc::image');
      const viewType = r.readEnum('ImageViewDesc::view_type', IMAGE_VIEW_TYPE);
      const format = r.readEnum('ImageViewDesc::format', IMAGE_FORMAT);
      return {
        name: 'CreateImageView',
        view,
        label,
        image,
        viewType,
        format,
        range: r.readSubresourceRange(),
      };
    }
    case CREATE_SAMPLER_TAG: {
      // Spelled out one field at a time, for `CreateImage`'s reason with six
      // fields instead of two: three `FilterMode` bytes and three
      // `SamplerAddressMode` bytes go over back to back, and any two of the six
      // read in the wrong order still decodes to a sampler.
      //
      // The three floats cross verbatim, SENTINEL INCLUDED. `lodMax` is
      // `f32::MAX` for a `SamplerDesc::default`, meaning "no limit", and
      // resolving it is the replayer's job — `gpu-replay.js` argues what it
      // resolves to, and it is not an absent member. `anisotropy` is whatever
      // the caller passed, fractional values and values past the device's cap
      // included, because every `f32` bit pattern is a value the wire form
      // claims.
      const sampler = r.readHandle('CreateSampler::sampler');
      const label = r.readOptString('SamplerDesc::label');
      const magFilter = r.readEnum('SamplerDesc::mag_filter', FILTER_MODE);
      const minFilter = r.readEnum('SamplerDesc::min_filter', FILTER_MODE);
      const mipFilter = r.readEnum('SamplerDesc::mip_filter', FILTER_MODE);
      const addressMode = [
        r.readEnum('SamplerDesc::address_mode', SAMPLER_ADDRESS_MODE),
        r.readEnum('SamplerDesc::address_mode', SAMPLER_ADDRESS_MODE),
        r.readEnum('SamplerDesc::address_mode', SAMPLER_ADDRESS_MODE),
      ];
      const lodMin = r.readF32();
      const lodMax = r.readF32();
      const anisotropy = r.readF32();
      return {
        name: 'CreateSampler',
        sampler,
        label,
        magFilter,
        minFilter,
        mipFilter,
        addressMode,
        lodMin,
        lodMax,
        anisotropy,
        compare: r.readOptEnum('SamplerDesc::compare', COMPARE_OP),
      };
    }
    case CREATE_QUERY_SET_TAG: {
      // The handle, the label, the kind code, then the count. All three kinds
      // decode although the replayer serves only `Occlusion`: the wire carries
      // what the caller wrote, and `gpu-replay.js` names each refusal.
      const set = r.readHandle('CreateQuerySet::set');
      const label = r.readOptString('QuerySetDesc::label');
      const kind = r.readEnum('QuerySetDesc::kind', QUERY_KIND);
      return { name: 'CreateQuerySet', set, label, kind, count: r.readU32() };
    }
    default:
      return null;
  }
}

/**
 * Bind-group layout and bind-group creation commands.
 *
 * @param {number} tag
 * @param {ByteReader} r
 * @returns {object | null}
 */
function decodeCreateBinding(tag, r) {
  switch (tag) {
    case CREATE_BIND_GROUP_LAYOUT_TAG: {
      // **A counted list of structs**, which nothing before this command
      // carries: `dynamic_offsets` is a list of scalars whose stride cannot be
      // wrong, and this one is five fields deep with an enum whose payloads have
      // different lengths.
      //
      // The entries are pushed in wire order and NEVER SORTED OR KEYED BY
      // `binding`. `docs/browser.md` says why: the slice is
      // order-sensitive, because a `VARIABLE_COUNT` entry must be both last in
      // it and highest-numbered, and the first half of that rule is a property
      // of the *list* rather than of its contents. The fixture carries a layout
      // whose two entries share a binding number, so a decoder that rebuilt the
      // list from them loses one.
      const layout = r.readHandle('CreateBindGroupLayout::layout');
      const label = r.readOptString('BindGroupLayoutDesc::label');
      const count = r.readCount('BindGroupLayoutDesc::entries');
      const entries = [];
      for (let i = 0; i < count; i += 1) {
        entries.push(r.readBindGroupLayoutEntry());
      }
      return { name: 'CreateBindGroupLayout', layout, label, entries };
    }
    case CREATE_BIND_GROUP_TAG: {
      // **The second counted list of structs**, and deeper than the layout's:
      // each entry carries a `BindingResource` whose variants have
      // different-length bodies, so a stride out by a byte decodes the next entry
      // out of the middle of this one.
      //
      // The entries are pushed in wire order and NEVER KEYED BY `binding`: an
      // entry's `arrayIndex` is the bindless write path, so two entries may share
      // a binding, and a decoder that rebuilt the list from binding numbers would
      // lose one.
      const group = r.readHandle('CreateBindGroup::group');
      const label = r.readOptString('BindGroupDesc::label');
      const layout = r.readHandle('BindGroupDesc::layout');
      const count = r.readCount('BindGroupDesc::entries');
      const entries = [];
      for (let i = 0; i < count; i += 1) {
        entries.push(r.readBindGroupEntry());
      }
      return {
        name: 'CreateBindGroup',
        group,
        label,
        layout,
        entries,
        // An optional scalar behind a presence byte, as `create_sampler`'s
        // `compare` is: `Some(0)` and `None` must stay distinct.
        variableCount: r.readOptU32('BindGroupDesc::variable_count'),
      };
    }
    default:
      return null;
  }
}

/**
 * Shader module, pipeline layout, and compute/graphics pipeline creation commands.
 *
 * @param {number} tag
 * @param {ByteReader} r
 * @returns {object | null}
 */
function decodeCreatePipeline(tag, r) {
  switch (tag) {
    case CREATE_SHADER_MODULE_TAG: {
      // **The heaviest descriptor on the seam, and every field is traversed even
      // though a browser reads only WGSL.** The four artifacts do not share an
      // absence convention, and each is decoded by its own convention: `spirv`
      // empty is absent (a word array), `wgsl` and `msl` keep `Some("")` apart
      // from `None` through {@link ByteReader#readOptString}, and `dxil`'s empty
      // list is absence while a pair with an empty container is a present,
      // truncated artifact. The words are decoded in order so the cursor lands on
      // the WGSL after them — reading a later field before skipping `spirv` would
      // decode the wrong bytes for every field that follows.
      const module = r.readHandle('CreateShaderModule::module');
      const label = r.readOptString('ShaderModuleDesc::label');
      const spirv = r.readWords('ShaderModuleDesc::spirv');
      const wgsl = r.readOptString('ShaderModuleDesc::wgsl');
      const msl = r.readOptString('ShaderModuleDesc::msl');
      return {
        name: 'CreateShaderModule',
        module,
        label,
        spirv,
        wgsl,
        msl,
        dxil: r.readDxil('ShaderModuleDesc::dxil'),
      };
    }
    case CREATE_PIPELINE_LAYOUT_TAG: {
      // **A counted list of bare handles, in set order** — what a shader's
      // `@group(n)` indexes — so it is pushed in wire order and never sorted, and
      // a single-element list would prove nothing about that. The fixture carries
      // a two-layout pipeline layout for exactly that reason. `pushConstants`
      // crosses whole even though WebGPU has none at all: `gpu-replay.js` refuses
      // a present one by name, and it can only refuse what it was told.
      const layout = r.readHandle('CreatePipelineLayout::layout');
      const label = r.readOptString('PipelineLayoutDesc::label');
      const count = r.readCount('PipelineLayoutDesc::bind_group_layouts');
      const bindGroupLayouts = [];
      for (let i = 0; i < count; i += 1) {
        bindGroupLayouts.push(
          r.readHandle('PipelineLayoutDesc::bind_group_layouts')
        );
      }
      return {
        name: 'CreatePipelineLayout',
        layout,
        label,
        bindGroupLayouts,
        pushConstants: r.readOptPushConstantRange(
          'PipelineLayoutDesc::push_constants'
        ),
      };
    }
    case CREATE_COMPUTE_PIPELINE_TAG: {
      // **TWO HANDLES INTO TWO DIFFERENT TABLES.** `layout` resolves against the
      // pipeline-layout table and `module` against the shader-module table, and a
      // handle carries no kind, so which table each indexes is the wire position
      // and nothing else — spelled out one at a time so the two cannot be read in
      // the other order. `entryPoint` is a bare string, always present.
      //
      // `workgroupSize` is three `u32`s and crosses whole even though a WebGPU
      // replayer drops it: WebGPU reads the size from the module's
      // `@workgroup_size`, but `crcbl_hal::ComputePipelineDesc` carries it because
      // Metal has nowhere else to declare it. `gpu-replay.js` drops it there.
      const pipeline = r.readHandle('CreateComputePipeline::pipeline');
      const label = r.readOptString('ComputePipelineDesc::label');
      const layout = r.readHandle('ComputePipelineDesc::layout');
      const module = r.readHandle('ShaderEntry::module');
      const entryPoint = r.readString('ShaderEntry::entry_point');
      const workgroupSize = [r.readU32(), r.readU32(), r.readU32()];
      return {
        name: 'CreateComputePipeline',
        pipeline,
        label,
        layout,
        module,
        entryPoint,
        workgroupSize,
      };
    }
    case CREATE_GRAPHICS_PIPELINE_TAG: {
      // **The largest descriptor on the seam, and the deepest.** The vertex stage
      // is a module handle and an entry point and no buffer layout — vertex
      // pulling, so `GPUVertexState.buffers` is the empty array — and the fragment
      // stage rides a presence byte, `null` for a depth-only pass. `layout`,
      // `vertexModule` and the fragment module all resolve out of different tables
      // by their wire position, since a handle carries no kind. The four state
      // blocks that follow are read through `ByteReader`'s field readers, deepest of
      // them the depth-stencil chain. Nothing is validated: every "WebGPU cannot
      // express it" refusal is `gpu-replay.js`'s, which can only refuse what it
      // was told.
      const pipeline = r.readHandle('CreateGraphicsPipeline::pipeline');
      const label = r.readOptString('GraphicsPipelineDesc::label');
      const layout = r.readHandle('GraphicsPipelineDesc::layout');
      const vertexModule = r.readHandle('ShaderEntry::module');
      const vertexEntryPoint = r.readString('ShaderEntry::entry_point');
      const fragment = r.readPresent('GraphicsPipelineDesc::fragment')
        ? {
            module: r.readHandle('ShaderEntry::module'),
            entryPoint: r.readString('ShaderEntry::entry_point'),
          }
        : null;
      const primitive = r.readPrimitiveState();
      const depthStencil = r.readPresent('GraphicsPipelineDesc::depth_stencil')
        ? r.readDepthStencilState()
        : null;
      const multisample = r.readMultisampleState();
      const count = r.readCount('GraphicsPipelineDesc::color_targets');
      const colorTargets = [];
      for (let i = 0; i < count; i += 1) {
        colorTargets.push(r.readColorTargetState());
      }
      return {
        name: 'CreateGraphicsPipeline',
        pipeline,
        label,
        layout,
        vertexModule,
        vertexEntryPoint,
        fragment,
        primitive,
        depthStencil,
        multisample,
        colorTargets,
      };
    }
    default:
      return null;
  }
}

/**
 * Resource-destruction commands.
 *
 * @param {number} tag
 * @param {ByteReader} r
 * @returns {object | null}
 */
function decodeDestroy(tag, r) {
  switch (tag) {
    case DESTROY_QUERY_SET_TAG:
      // Its own tag and its own table again, and — like the pipeline destroys —
      // one whose empty slot is the *ordinary* case: a caller that asked for a
      // timestamp set got an `Err` and destroys the handle it pre-allocated.
      return {
        name: 'DestroyQuerySet',
        set: r.readHandle('DestroyQuerySet::set'),
      };
    case DESTROY_GRAPHICS_PIPELINE_TAG:
      // Its own tag and its own table again: a graphics pipeline's id is allowed
      // to be the same eight bytes as anything else's, and — like the
      // compute-pipeline destroy — the one whose empty slot is the *ordinary*
      // case, since the replayer refuses a pipeline it cannot build and the caller
      // destroys the pre-allocated handle regardless.
      return {
        name: 'DestroyGraphicsPipeline',
        pipeline: r.readHandle('DestroyGraphicsPipeline::pipeline'),
      };
    case DESTROY_COMPUTE_PIPELINE_TAG:
      // Its own tag and its own table again: a compute pipeline's id is allowed to
      // be the same eight bytes as anything else's, and — like the pipeline-layout
      // destroy — the one whose empty slot is the *ordinary* case, since the
      // replayer refuses a pipeline it cannot build (an unresolvable layout or
      // module) and the caller destroys the pre-allocated handle regardless.
      return {
        name: 'DestroyComputePipeline',
        pipeline: r.readHandle('DestroyComputePipeline::pipeline'),
      };
    case DESTROY_SHADER_MODULE_TAG:
      // Its own tag and its own table again: a shader module's id is allowed to
      // be the same eight bytes as anything else's.
      return {
        name: 'DestroyShaderModule',
        module: r.readHandle('DestroyShaderModule::module'),
      };
    case DESTROY_PIPELINE_LAYOUT_TAG:
      // Its own tag and its own table again, and — like the bind-group layout's
      // destroy — the one whose empty slot is the *ordinary* case: the replayer
      // refuses a layout it cannot express (a present push-constant range, an
      // unresolvable bind-group layout), so the handle the caller pre-allocated
      // is released with nothing behind it every time that happens.
      return {
        name: 'DestroyPipelineLayout',
        layout: r.readHandle('DestroyPipelineLayout::layout'),
      };
    case DESTROY_BIND_GROUP_LAYOUT_TAG:
      // Its own tag and its own table again, and the destroy whose empty slot is
      // the *ordinary* case: the replayer refuses a layout it cannot express —
      // any `BindingFlags`, any `count` but one, a mesh or task stage — so the
      // handle the caller pre-allocated is released with nothing behind it every
      // time that happens.
      return {
        name: 'DestroyBindGroupLayout',
        layout: r.readHandle('DestroyBindGroupLayout::layout'),
      };
    case DESTROY_BIND_GROUP_TAG:
      // Its own tag and its own table again: a bind group's id is allowed to be
      // the same eight bytes as anything else's.
      return {
        name: 'DestroyBindGroup',
        group: r.readHandle('DestroyBindGroup::group'),
      };
    case DESTROY_BUFFER_TAG:
      return {
        name: 'DestroyBuffer',
        buffer: r.readHandle('DestroyBuffer::buffer'),
      };
    case DESTROY_SURFACE_TAG:
      return {
        name: 'DestroySurface',
        surface: r.readHandle('DestroySurface::surface'),
      };
    case DESTROY_IMAGE_TAG:
      return {
        name: 'DestroyImage',
        image: r.readHandle('DestroyImage::image'),
      };
    case DESTROY_IMAGE_VIEW_TAG:
      // Its own tag rather than a kind byte on one destroy: the opcode is what
      // says which table an id indexes, and a view's table and its image's
      // genuinely issue identical bits.
      return {
        name: 'DestroyImageView',
        view: r.readHandle('DestroyImageView::view'),
      };
    case DESTROY_SAMPLER_TAG:
      // Its own tag again, and its own table on the far side: a sampler's id
      // and an image's are allowed to be the same eight bytes, and the probe's
      // deliberately are.
      return {
        name: 'DestroySampler',
        sampler: r.readHandle('DestroySampler::sampler'),
      };
    case DESTROY_READBACK_TAG:
      return {
        name: 'DestroyReadback',
        readback: r.readHandle('DestroyReadback::readback'),
      };
    case DESTROY_COMMAND_BUFFER_TAG:
      return {
        name: 'DestroyCommandBuffer',
        commandBuffer: r.readHandle('DestroyCommandBuffer::command_buffer'),
      };
    default:
      return null;
  }
}

/**
 * Command-encoder lifecycle, debug-label, and barrier commands.
 *
 * @param {number} tag
 * @param {ByteReader} r
 * @returns {object | null}
 */
function decodeEncoder(tag, r) {
  switch (tag) {
    case BEGIN_DEBUG_LABEL_TAG:
      return {
        name: 'BeginDebugLabel',
        label: r.readString('BeginDebugLabel::label'),
      };
    case END_DEBUG_LABEL_TAG:
      // Body-less: it closes the region `BeginDebugLabel` opened, without naming
      // it — the replayer pops the scope that pushed. See `gpu-replay.js`.
      return { name: 'EndDebugLabel' };
    case INSERT_DEBUG_MARKER_TAG:
      // The same field `BeginDebugLabel` carries; only the tag says which of the
      // two the replayer calls.
      return {
        name: 'InsertDebugMarker',
        label: r.readString('InsertDebugMarker::label'),
      };
    case CREATE_COMMAND_ENCODER_TAG:
      // No handle: the encoder is the replayer's implicit-current one, as
      // `crcbl-hal`'s recording methods assume no receiver. `queue` crosses and
      // selects no queue — WebGPU has one implicit queue — so the replayer drops
      // it, the way it drops a compute pipeline's `workgroupSize`.
      return {
        name: 'CreateCommandEncoder',
        label: r.readOptString('CommandEncoderDesc::label'),
        queue: r.readHandle('CommandEncoderDesc::queue'),
      };
    case FINISH_TAG:
      // Names the caller-allocated command buffer the encoder seals into.
      return {
        name: 'Finish',
        commandBuffer: r.readHandle('Finish::command_buffer'),
      };
    case PIPELINE_BARRIER_TAG: {
      // The `Barriers` batch: the counted buffer list, the counted image list,
      // then the `global` flag. Decoded whole for wire fidelity — the replayer
      // records nothing, because WebGPU tracks resource state itself. See
      // `gpu-replay.js`.
      const bufferCount = r.readCount('Barriers::buffers');
      const buffers = [];
      for (let i = 0; i < bufferCount; i += 1) {
        buffers.push(r.readBufferBarrier());
      }
      const imageCount = r.readCount('Barriers::images');
      const images = [];
      for (let i = 0; i < imageCount; i += 1) {
        images.push(r.readImageBarrier());
      }
      const global = r.readPresent('Barriers::global');
      return { name: 'PipelineBarrier', buffers, images, global };
    }
    default:
      return null;
  }
}

/**
 * Render-pass lifecycle and pipeline/state binding commands.
 *
 * @param {number} tag
 * @param {ByteReader} r
 * @returns {object | null}
 */
function decodeRenderPass(tag, r) {
  switch (tag) {
    case BEGIN_RENDER_PASS_TAG: {
      const label = r.readOptString('RenderPassDesc::label');
      const count = r.readCount('RenderPassDesc::color_attachments');
      const colorAttachments = [];
      for (let i = 0; i < count; i += 1) {
        colorAttachments.push(r.readColorAttachment());
      }
      const depthStencilAttachment = r.readPresent(
        'RenderPassDesc::depth_stencil_attachment'
      )
        ? r.readDepthStencilAttachment()
        : null;
      const renderArea = r.readRect();
      return {
        name: 'BeginRenderPass',
        label,
        colorAttachments,
        depthStencilAttachment,
        renderArea,
        timestampWrites: r.readTimestampWrites(
          'RenderPassDesc::timestamp_writes'
        ),
      };
    }
    case BIND_GRAPHICS_PIPELINE_TAG:
      return {
        name: 'BindGraphicsPipeline',
        pipeline: r.readHandle('BindGraphicsPipeline::pipeline'),
      };
    case BIND_GROUP_TAG: {
      const slot = r.readU32();
      const group = r.readHandle('BindGroup::group');
      const count = r.readCount('BindGroup::dynamic_offsets');
      const dynamicOffsets = [];
      for (let i = 0; i < count; i += 1) {
        dynamicOffsets.push(r.readU32());
      }
      return {
        name: 'BindGroup',
        slot,
        group,
        dynamicOffsets,
        layout: r.readHandle('BindGroup::layout'),
      };
    }
    case PUSH_CONSTANTS_TAG:
      return {
        name: 'PushConstants',
        stages: r.readFlags('PushConstants::stages', SHADER_STAGES),
        offset: r.readU32(),
        data: r.readField('PushConstants::data'),
        layout: r.readHandle('PushConstants::layout'),
      };
    case SET_VIEWPORT_TAG: {
      // `Viewport` in declaration order: the rectangle's four floats, then the
      // depth range's two. See `gpu-replay.js`.
      const x = r.readF32();
      const y = r.readF32();
      const width = r.readF32();
      const height = r.readF32();
      const depthMin = r.readF32();
      const depthMax = r.readF32();
      return {
        name: 'SetViewport',
        viewport: { x, y, width, height, depthMin, depthMax },
      };
    }
    case SET_SCISSOR_TAG:
      // `Rect2d`, the same shape `render_area` carries. `x`/`y` are signed on
      // the wire; `setScissorRect` takes unsigned, so a negative is the
      // replayer's to refuse. See `gpu-replay.js`.
      return { name: 'SetScissor', rect: r.readRect() };
    case SET_STENCIL_REFERENCE_TAG:
      // One `u32`, which is what WebGPU's `GPUStencilValue` is too, so nothing
      // narrows it. See `gpu-replay.js`.
      return { name: 'SetStencilReference', reference: r.readU32() };
    case BIND_INDEX_BUFFER_TAG: {
      // The buffer, its byte offset (`u64`, `BigInt`), then the index-format
      // code. See `gpu-replay.js`.
      const buffer = r.readHandle('BindIndexBuffer::buffer');
      const offset = r.readU64();
      const format = r.readEnum('BindIndexBuffer::format', INDEX_FORMAT);
      return { name: 'BindIndexBuffer', buffer, offset, format };
    }
    case END_RENDER_PASS_TAG:
      // Body-less: it closes the pass `BeginRenderPass` opened, on the
      // implicit-current encoder.
      return { name: 'EndRenderPass' };
    default:
      return null;
  }
}

/**
 * Direct and indirect draw commands.
 *
 * @param {number} tag
 * @param {ByteReader} r
 * @returns {object | null}
 */
function decodeDraw(tag, r) {
  switch (tag) {
    case DRAW_TAG: {
      // Spelled out rather than built inline: the two halves of each range are
      // read in source order either way, but relying on that to get the field
      // order right reads as a coincidence.
      const firstVertex = r.readU32();
      const lastVertex = r.readU32();
      const firstInstance = r.readU32();
      const lastInstance = r.readU32();
      return {
        name: 'Draw',
        vertices: { start: firstVertex, end: lastVertex },
        instances: { start: firstInstance, end: lastInstance },
      };
    }
    case DRAW_INDEXED_TAG: {
      // The index range's start and end, the signed `baseVertex`, then the
      // instance range's start and end — spelled out for `DRAW_TAG`'s reason.
      // See `gpu-replay.js`.
      const firstIndex = r.readU32();
      const lastIndex = r.readU32();
      const baseVertex = r.readI32();
      const firstInstance = r.readU32();
      const lastInstance = r.readU32();
      return {
        name: 'DrawIndexed',
        indices: { start: firstIndex, end: lastIndex },
        baseVertex,
        instances: { start: firstInstance, end: lastInstance },
      };
    }
    case DRAW_INDIRECT_TAG: {
      // The argument buffer, its byte offset (`u64`, `BigInt`), the CPU-known
      // draw count, then the stride. The replayer unrolls the count into that
      // many single-draw calls. See `gpu-replay.js`.
      const buffer = r.readHandle('DrawIndirect::buffer');
      const offset = r.readU64();
      const drawCount = r.readU32();
      const stride = r.readU32();
      return { name: 'DrawIndirect', buffer, offset, drawCount, stride };
    }
    case DRAW_INDEXED_INDIRECT_TAG: {
      // The same four fields `DRAW_INDIRECT_TAG` carries, in the same order —
      // only the argument layout the replayer's call reads differs. See
      // `gpu-replay.js`.
      const buffer = r.readHandle('DrawIndexedIndirect::buffer');
      const offset = r.readU64();
      const drawCount = r.readU32();
      const stride = r.readU32();
      return { name: 'DrawIndexedIndirect', buffer, offset, drawCount, stride };
    }
    default:
      return null;
  }
}

/**
 * Compute-pass lifecycle and dispatch commands.
 *
 * @param {number} tag
 * @param {ByteReader} r
 * @returns {object | null}
 */
function decodeCompute(tag, r) {
  switch (tag) {
    case BEGIN_COMPUTE_PASS_TAG: {
      // `ComputePassDesc` is a label and the pass's two timestamps — compute
      // has no attachments.
      const label = r.readOptString('ComputePassDesc::label');
      return {
        name: 'BeginComputePass',
        label,
        timestampWrites: r.readTimestampWrites(
          'ComputePassDesc::timestamp_writes'
        ),
      };
    }
    case BIND_COMPUTE_PIPELINE_TAG:
      return {
        name: 'BindComputePipeline',
        pipeline: r.readHandle('BindComputePipeline::pipeline'),
      };
    case END_COMPUTE_PASS_TAG:
      // Body-less: it closes the pass `BeginComputePass` opened, on the
      // implicit-current encoder.
      return { name: 'EndComputePass' };
    case DISPATCH_TAG:
      // The three workgroup counts, in the order the HAL call takes them.
      return {
        name: 'Dispatch',
        x: r.readU32(),
        y: r.readU32(),
        z: r.readU32(),
      };
    case DISPATCH_INDIRECT_TAG: {
      // The argument buffer, then its byte offset (`u64`, `BigInt`). No count
      // and no stride: WebGPU's `dispatchWorkgroupsIndirect` is a single
      // dispatch, so there is nothing to unroll. See `gpu-replay.js`.
      const buffer = r.readHandle('DispatchIndirect::buffer');
      return { name: 'DispatchIndirect', buffer, offset: r.readU64() };
    }
    default:
      return null;
  }
}

/**
 * Buffer/image copy, clear, and write commands.
 *
 * @param {number} tag
 * @param {ByteReader} r
 * @returns {object | null}
 */
function decodeCopy(tag, r) {
  switch (tag) {
    case COPY_IMAGE_TO_BUFFER_TAG: {
      // `BufferImageCopy` in declaration order; the direction is the tag, never a
      // field. `bufferRowLength` is in TEXELS and `0` is tightly packed — both
      // cross verbatim, and turning texels into 256-aligned bytes is the
      // replayer's, which is the only side that has the texture's format. See
      // `gpu-replay.js`.
      const buffer = r.readHandle('BufferImageCopy::buffer');
      const bufferOffset = r.readU64();
      const bufferRowLength = r.readU32();
      const bufferImageHeight = r.readU32();
      const image = r.readHandle('BufferImageCopy::image');
      const imageSubresource = r.readSubresourceLayers();
      const imageOffset = r.readOffset();
      const imageExtent = r.readExtent();
      return {
        name: 'CopyImageToBuffer',
        buffer,
        bufferOffset,
        bufferRowLength,
        bufferImageHeight,
        image,
        imageSubresource,
        imageOffset,
        imageExtent,
      };
    }
    case COPY_BUFFER_TO_BUFFER_TAG: {
      // `BufferCopy` in declaration order: source and its offset, destination
      // and its offset, then the size. The two offsets and the size are `u64`,
      // read as `BigInt`.
      const src = r.readHandle('BufferCopy::src');
      const srcOffset = r.readU64();
      const dst = r.readHandle('BufferCopy::dst');
      const dstOffset = r.readU64();
      const size = r.readU64();
      return {
        name: 'CopyBufferToBuffer',
        copy: { src, srcOffset, dst, dstOffset, size },
      };
    }
    case COPY_BUFFER_TO_IMAGE_TAG: {
      // `BufferImageCopy` in declaration order, the same layout
      // `CopyImageToBuffer` reads; the direction is the tag, never a field.
      // `bufferRowLength` is in TEXELS and `0` is tightly packed, the texel→byte
      // conversion the replayer's. See `gpu-replay.js`.
      const buffer = r.readHandle('BufferImageCopy::buffer');
      const bufferOffset = r.readU64();
      const bufferRowLength = r.readU32();
      const bufferImageHeight = r.readU32();
      const image = r.readHandle('BufferImageCopy::image');
      const imageSubresource = r.readSubresourceLayers();
      const imageOffset = r.readOffset();
      const imageExtent = r.readExtent();
      return {
        name: 'CopyBufferToImage',
        buffer,
        bufferOffset,
        bufferRowLength,
        bufferImageHeight,
        image,
        imageSubresource,
        imageOffset,
        imageExtent,
      };
    }
    case COPY_IMAGE_TO_IMAGE_TAG: {
      // `ImageCopy` in declaration order: source, its subresource and offset,
      // destination, its subresource and offset, then the shared extent.
      const src = r.readHandle('ImageCopy::src');
      const srcSubresource = r.readSubresourceLayers();
      const srcOffset = r.readOffset();
      const dst = r.readHandle('ImageCopy::dst');
      const dstSubresource = r.readSubresourceLayers();
      const dstOffset = r.readOffset();
      const extent = r.readExtent();
      return {
        name: 'CopyImageToImage',
        copy: {
          src,
          srcSubresource,
          srcOffset,
          dst,
          dstSubresource,
          dstOffset,
          extent,
        },
      };
    }
    case CLEAR_BUFFER_TAG: {
      // The buffer, then its offset and size (`u64`, `BigInt`). It carried a
      // trailing `u32` value until `STREAM_VERSION` 5, and the replayer refused
      // every non-zero one; the seam dropped the value instead, so a clear is
      // all this can be and there is nothing left to refuse.
      const buffer = r.readHandle('ClearBuffer::buffer');
      const offset = r.readU64();
      const size = r.readU64();
      return { name: 'ClearBuffer', buffer, offset, size };
    }
    case WRITE_BUFFER_TAG: {
      // A host→buffer upload: the buffer, its byte offset (`u64`, `BigInt`),
      // then the bytes. The payload arrives as its own `Uint8Array`, exactly as
      // `PushConstants::data` does. See `gpu-replay.js`.
      const buffer = r.readHandle('WriteBuffer::buffer');
      const offset = r.readU64();
      const data = r.readField('WriteBuffer::data');
      return { name: 'WriteBuffer', buffer, offset, data };
    }
    default:
      return null;
  }
}

/**
 * Query-set reset, resolve, and readback commands.
 *
 * @param {number} tag
 * @param {ByteReader} r
 * @returns {object | null}
 */
function decodeQuery(tag, r) {
  switch (tag) {
    case RESET_QUERY_SET_TAG: {
      // The set, then the range as a first index and a count — never as its two
      // ends, so an empty range is `0` rather than something this decoder would
      // have to check for inversion. The replayer records nothing for it; see
      // `gpu-replay.js`.
      const set = r.readHandle('ResetQuerySet::set');
      return {
        name: 'ResetQuerySet',
        set,
        firstQuery: r.readU32(),
        queryCount: r.readU32(),
      };
    }
    case RESOLVE_QUERY_SET_TAG: {
      // The set and its range, then the destination and its byte offset (`u64`,
      // `BigInt`). The two rules WebGPU imposes on that destination — a
      // 256-aligned offset and `QUERY_RESOLVE` usage — are the replayer's, which
      // is where the buffer's usage bits are.
      const set = r.readHandle('ResolveQuerySet::set');
      const firstQuery = r.readU32();
      const queryCount = r.readU32();
      const dst = r.readHandle('ResolveQuerySet::dst');
      return {
        name: 'ResolveQuerySet',
        set,
        firstQuery,
        queryCount,
        dst,
        dstOffset: r.readU64(),
      };
    }
    case QUERY_RESULTS_TAG: {
      // The set and the range to read. Answered, by a `QueryResults` reply
      // naming this command's sequence — see `gpu-replay.js` for why serving it
      // costs a resolve, a copy and a map.
      const set = r.readHandle('QueryResults::set');
      return {
        name: 'QueryResults',
        set,
        firstQuery: r.readU32(),
        queryCount: r.readU32(),
      };
    }
    default:
      return null;
  }
}

/**
 * Swapchain creation, acquisition, presentation, and reconfiguration commands.
 *
 * @param {number} tag
 * @param {ByteReader} r
 * @returns {object | null}
 */
function decodePresent(tag, r) {
  switch (tag) {
    case CREATE_SWAPCHAIN_TAG: {
      // `SwapchainDesc` in declaration order behind the caller-allocated handle:
      // the surface, the format, the extent's two components, the image count,
      // then the present-mode and composite-alpha enum codes. `imageCount` and
      // `presentMode` are carried verbatim even though the replayer drops them —
      // a browser only offers fifo and manages its own buffering.
      const swapchain = r.readHandle('CreateSwapchain::swapchain');
      const label = r.readOptString('SwapchainDesc::label');
      const surface = r.readHandle('SwapchainDesc::surface');
      const format = r.readEnum('SwapchainDesc::format', IMAGE_FORMAT);
      const width = r.readU32();
      const height = r.readU32();
      const imageCount = r.readU32();
      const presentMode = r.readEnum(
        'SwapchainDesc::present_mode',
        SWAPCHAIN_PRESENT_MODE
      );
      const compositeAlpha = r.readEnum(
        'SwapchainDesc::composite_alpha',
        SWAPCHAIN_COMPOSITE_ALPHA
      );
      return {
        name: 'CreateSwapchain',
        swapchain,
        label,
        surface,
        format,
        extent: { width, height },
        imageCount,
        presentMode,
        compositeAlpha,
      };
    }
    case ACQUIRE_NEXT_FRAME_TAG: {
      // The swapchain, then the two caller-allocated handles the acquired texture
      // and its view are filed under — three handles that mean different things,
      // so spelled out one at a time.
      const swapchain = r.readHandle('AcquireNextFrame::swapchain');
      const image = r.readHandle('AcquireNextFrame::image');
      const view = r.readHandle('AcquireNextFrame::view');
      return { name: 'AcquireNextFrame', swapchain, image, view };
    }
    case PRESENT_TAG: {
      // The swapchain, the counted waits, then the optional `presentId` behind a
      // presence byte. The wait list is decoded whole so the replayer can refuse
      // a non-empty one by name — WebGPU has no semaphores. `presentId` is a
      // `u64`, a `BigInt`.
      const swapchain = r.readHandle('PresentInfo::swapchain');
      const waitCount = r.readCount('PresentInfo::waits');
      const waits = [];
      for (let i = 0; i < waitCount; i += 1) {
        waits.push(r.readHandle('PresentInfo::waits'));
      }
      const presentId = r.readPresent('PresentInfo::present_id')
        ? r.readU64()
        : null;
      return { name: 'Present', swapchain, waits, presentId };
    }
    case DESTROY_SWAPCHAIN_TAG:
      return {
        name: 'DestroySwapchain',
        swapchain: r.readHandle('DestroySwapchain::swapchain'),
      };
    case RECONFIGURE_SWAPCHAIN_TAG: {
      // The same `SwapchainDesc` layout `CreateSwapchain` decodes, behind the
      // handle of the swapchain to re-configure. Parallel to that arm rather than
      // sharing a helper: the two produce different command names and the fixture
      // round-trip is what proves they stay in step.
      const swapchain = r.readHandle('ReconfigureSwapchain::swapchain');
      const label = r.readOptString('SwapchainDesc::label');
      const surface = r.readHandle('SwapchainDesc::surface');
      const format = r.readEnum('SwapchainDesc::format', IMAGE_FORMAT);
      const width = r.readU32();
      const height = r.readU32();
      const imageCount = r.readU32();
      const presentMode = r.readEnum(
        'SwapchainDesc::present_mode',
        SWAPCHAIN_PRESENT_MODE
      );
      const compositeAlpha = r.readEnum(
        'SwapchainDesc::composite_alpha',
        SWAPCHAIN_COMPOSITE_ALPHA
      );
      return {
        name: 'ReconfigureSwapchain',
        swapchain,
        label,
        surface,
        format,
        extent: { width, height },
        imageCount,
        presentMode,
        compositeAlpha,
      };
    }
    default:
      return null;
  }
}

/**
 * Queue submission, buffer readback, and device-error commands.
 *
 * @param {number} tag
 * @param {ByteReader} r
 * @returns {object | null}
 */
function decodeDevice(tag, r) {
  switch (tag) {
    case SUBMIT_TAG: {
      // The command buffers, then the counted waits and signals. The two
      // semaphore lists are empty on every frame WebGPU can honour; a non-empty
      // one is decoded whole so the replayer can refuse it by name.
      const bufferCount = r.readCount('SubmitInfo::command_buffers');
      const commandBuffers = [];
      for (let i = 0; i < bufferCount; i += 1) {
        commandBuffers.push(r.readHandle('SubmitInfo::command_buffers'));
      }
      const waitCount = r.readCount('SubmitInfo::waits');
      const waits = [];
      for (let i = 0; i < waitCount; i += 1) {
        waits.push(r.readSemaphore('SubmitInfo::waits'));
      }
      const signalCount = r.readCount('SubmitInfo::signals');
      const signals = [];
      for (let i = 0; i < signalCount; i += 1) {
        signals.push(r.readSemaphore('SubmitInfo::signals'));
      }
      return { name: 'Submit', commandBuffers, waits, signals };
    }
    case REQUEST_READBACK_TAG: {
      // The caller-allocated handle, then the `ReadbackDesc`. `after` rides a
      // presence byte: `null` is `mapAsync`, a present one is a semaphore wait
      // the replayer refuses. `offset` and `size` are `BigInt`s, a buffer's own
      // `u64`s.
      const readback = r.readHandle('RequestReadback::readback');
      const label = r.readOptString('ReadbackDesc::label');
      const buffer = r.readHandle('ReadbackDesc::buffer');
      const offset = r.readU64();
      const size = r.readU64();
      const after = r.readPresent('ReadbackDesc::after')
        ? r.readSemaphore('ReadbackDesc::after')
        : null;
      return {
        name: 'RequestReadback',
        readback,
        label,
        buffer,
        offset,
        size,
        after,
      };
    }
    case POLL_READBACK_TAG:
      return {
        name: 'PollReadback',
        readback: r.readHandle('PollReadback::readback'),
      };
    case TAKE_ERROR_TAG:
      // No body: the HAL call takes nothing and this seam holds one device, so
      // there is nothing to name. It is answered even when nothing went wrong —
      // an empty `deviceErrors` — because a command nobody answers leaves its
      // sequence waiting for ever on the far side, and this one is asked again
      // every time the engine's queue runs dry.
      return { name: 'TakeError' };
    default:
      return null;
  }
}

/**
 * Adapter enumeration, surface capabilities, and device request commands.
 *
 * @param {number} tag
 * @param {ByteReader} r
 * @returns {object | null}
 */
function decodeInstance(tag, r) {
  switch (tag) {
    case REQUEST_DEVICE_TAG: {
      // Spelled out rather than built inline, for `Draw`'s reason: the two
      // feature words are adjacent, identically typed and mean opposite things,
      // which is the pair a reader most easily swaps.
      const adapter = r.readU32();
      const label = r.readOptString('DeviceDesc::label');
      const requiredFeatures = r.readFeatures('DeviceDesc::required_features');
      const optionalFeatures = r.readFeatures('DeviceDesc::optional_features');
      return {
        name: 'RequestDevice',
        adapter,
        label,
        requiredFeatures,
        optionalFeatures,
        compatibleSurface: r.readOptHandle(),
      };
    }
    case SURFACE_CAPS_TAG:
      // No body: the HAL call's surface and adapter are validated where the
      // handle tables are and never cross. A decoder that still read them would
      // consume twelve bytes of whatever follows, which is why the corpus puts
      // a command after this one.
      return { name: 'SurfaceCaps' };
    case ENUMERATE_ADAPTERS_TAG:
      // No body either, and last in the corpus: a decoder that read one field
      // too many here runs off the end of the buffer rather than into a
      // neighbour, which is why `stream-decode.mjs` sweeps every truncation.
      return { name: 'EnumerateAdapters' };
    default:
      return null;
  }
}
