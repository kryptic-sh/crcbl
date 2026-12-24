// WebGPU stubs and stub-building helpers for `web/tools/gpu-replay.mjs`.

import { Replayer } from '../../engine/gpu-replay.js';

/**
 * Every `GPUErrorFilter` a `pushErrorScope` may name.
 *
 * Written out here rather than imported from the replayer, which does not
 * export its list: this is the *specification's* domain, and a stub that took
 * the list from the thing under test would accept whatever that thing decided
 * to push.
 */
export const ERROR_FILTERS = Object.freeze([
  'validation',
  'out-of-memory',
  'internal',
]);

/**
 * Lets every queued microtask and promise callback run.
 *
 * A `setTimeout` rather than an `await Promise.resolve()`: the replayer's chain
 * is several `.then`s deep and a macrotask boundary drains all of them however
 * many that becomes.
 */
export function settle() {
  return new Promise((resolve) => setTimeout(resolve, 0));
}

/**
 * A `navigator.gpu` that answers however the test needs.
 *
 * `canvasFormat` IS DELIBERATELY THE LESS COMMON ONE. Most browsers on most
 * machines prefer `'bgra8unorm'`, and a replayer that wrote its format list out
 * as a constant would almost certainly write that one first — so the stub says
 * `'rgba8unorm'`, and the expected list below has it first. A hardcoded answer
 * fails rather than passing by resemblance.
 *
 * @param {() => Promise<object | null>} answer
 * @param {object} [options]
 * @param {string} [options.canvasFormat] What `getPreferredCanvasFormat()` says.
 */
export function stubGpu(answer, { canvasFormat = 'rgba8unorm' } = {}) {
  const stub = {
    calls: 0,
    /** How many times the replayer asked which format the canvas prefers. */
    formatCalls: 0,
    requestAdapter() {
      stub.calls += 1;
      return answer();
    },
    getPreferredCanvasFormat() {
      stub.formatCalls += 1;
      return canvasFormat;
    },
  };
  return stub;
}

/**
 * A canvas as much as this seam sees of one: something with a `getContext`.
 *
 * `label` is what identifies the context it hands out, because the thing the
 * surface checks are about is *which* canvas answered — an implementation that
 * took the first entry in the registry rather than the one the command named
 * produces a context that is somebody else's, and nothing but identity
 * distinguishes them.
 *
 * `getContext` records what it was asked for and answers the same context
 * whatever that was, deliberately: a stub that returned `null` for anything but
 * `'webgpu'` would turn a replayer asking for the wrong string into a *surface
 * failure*, which is a different check's red. Here it lands on the one check
 * that is about the string.
 *
 * @param {string} label
 * @param {object} [options]
 * @param {boolean} [options.grants] Whether the canvas gives up a context at
 *   all. `false` is a browser with no WebGPU, or a canvas already bound to a
 *   `2d` context: `getContext` answers `null` rather than throwing.
 */
export function stubCanvas(label, { grants = true } = {}) {
  const context = {
    label,
    /**
     * How many times the replayer configured it. Zero until a swapchain is
     * created — `CreateSurface` must not configure, `CreateSwapchain` must.
     */
    configures: 0,
    /** @type {object | null} The last descriptor `configure` was handed. */
    configured: null,
    /** @param {object} descriptor */
    configure(descriptor) {
      context.configures += 1;
      context.configured = descriptor;
    },
    /** How many times the replayer unconfigured it. */
    unconfigures: 0,
    unconfigure() {
      context.unconfigures += 1;
      context.configured = null;
    },
    /** How many times the replayer acquired a frame from it. */
    acquires: 0,
    /**
     * The frame `getCurrentTexture` hands back. One texture reused across
     * acquires, as a real context reuses its per-configuration frame, so a test
     * can compare what the acquire filed against the same object.
     */
    frame: {
      label: `${label} frame`,
      views: [],
      createView(viewDesc = {}) {
        context.frame.views.push(viewDesc);
        return { label: viewDesc.label ?? '', of: context.frame };
      },
    },
    getCurrentTexture() {
      context.acquires += 1;
      return context.frame;
    },
  };
  const canvas = {
    label,
    context,
    /** @type {string[]} Every `getContext` argument, in order. */
    asked: [],
    /** @param {string} type */
    getContext(type) {
      canvas.asked.push(type);
      return grants ? context : null;
    },
  };
  return canvas;
}

/**
 * A `GPUSupportedLimits` with a **distinct** value in every member.
 *
 * Distinct on purpose and not plausible on purpose: the mapping is nineteen
 * assignments between two sets of names that mostly resemble each other, so two
 * members swapped is the likeliest way to get it wrong, and a stub full of
 * realistic numbers — where several members legitimately agree — would let that
 * pass. Every number here is its own.
 */
export function stubLimits() {
  return {
    maxTextureDimension2D: 101,
    maxTextureDimension3D: 102,
    maxTextureArrayLayers: 103,
    maxStorageBufferBindingSize: 104,
    maxUniformBufferBindingSize: 105,
    maxBindGroups: 106,
    maxColorAttachments: 107,
    maxComputeWorkgroupSizeX: 108,
    maxComputeWorkgroupSizeY: 109,
    maxComputeWorkgroupSizeZ: 110,
    maxComputeInvocationsPerWorkgroup: 111,
    maxComputeWorkgroupsPerDimension: 112,
    minUniformBufferOffsetAlignment: 113,
    minStorageBufferOffsetAlignment: 114,
    // Members WebGPU has that the seam does not read. Present so the stub is
    // shaped like the real thing, and so a mapping that reached for one of them
    // by mistake would land on a number nothing expects.
    maxBufferSize: 115,
    maxVertexBuffers: 116,
    maxBindingsPerBindGroup: 117,
    // Read by nothing in the reply either, and the whole reason a device is
    // asked for the adapter's ceilings: WebGPU's default is 8 and
    // `crcbl-render`'s draw-argument pass binds 14 storage buffers in one
    // compute layout.
    maxStorageBuffersPerShaderStage: 118,
  };
}

/**
 * An adapter shaped like the browser's, with every `info` field filled.
 *
 * `features` and `limits` are what a real `GPUAdapter` always has; the replayer
 * reads both to build its reply, so a stub without them is not one.
 *
 * @param {object} info
 * @param {string[]} [features] `GPUFeatureName`s the adapter reports.
 */
export function stubAdapter(info, features = []) {
  return { info, features: new Set(features), limits: stubLimits() };
}

/**
 * The commands this file dispatches on, taken from the committed fixture by
 * `main` before anything below runs.
 *
 * From the fixture rather than written out here, so what is replayed is a
 * command the Rust encoder really wrote — the same reason the expected fields
 * in `stream-decode.mjs` are *not* taken from a decoder.
 *
 * @type {{ enumerate: object, requestDevice: object, createSurface: object,
 *          surfaceCaps: object, createBuffer: object }}
 */
export const FROM_FIXTURE = {
  enumerate: null,
  requestDevice: null,
  createSurface: null,
  surfaceCaps: null,
  createBuffer: null,
};

/**
 * The fixture's three `CreateImage`s, with the one usage this backend refuses
 * taken off the third.
 *
 * **The third carries `ImageUsage::all()`**, which includes `PRESENT` — a flag
 * WebGPU has no bit for, so as written it is a refusal rather than a creation
 * and is driven as one below. Two of its views are the only ones exercising a
 * `D1` view and a stencil-only aspect, though, so those need it to exist: this
 * narrows the usage to the two flags a `D1` LUT would really carry and changes
 * nothing else. Every other field is still the command the Rust encoder wrote.
 *
 * @param {object[]} images
 */
export function creatableImages(images) {
  return images.map((image, at) =>
    at === 2 ? { ...image, usage: ['TRANSFER_DST', 'SAMPLED'] } : image
  );
}

/**
 * A replayer holding all three of the fixture's images, so that its views have
 * something to name.
 *
 * @param {object} [options]
 * @param {object} [options.device] What `requestDevice` resolves to.
 * @param {object[]} images The fixture's `CreateImage` commands.
 */
export async function readyWithImages(images, { device = stubDevice() } = {}) {
  const { replayer } = await readyWithDevice({ device });
  const made = creatableImages(images);
  for (const [at, image] of made.entries()) {
    replayer.replay(frameOf(image, BigInt(100 + at)));
  }
  return { replayer, device, images: made };
}

/** A one-command frame carrying `command` at `sequence`. */
export function frameOf(command, sequence) {
  return { baseSequence: sequence, commands: [command] };
}

/**
 * A `GPUSupportedLimits` for a **device**, distinct in every member from
 * `stubLimits`.
 *
 * The point of the whole device section: what the reply carries has to be read
 * off the *device*, and a replayer that read it off the adapter instead would
 * produce `stubLimits`'s numbers here. Every member differs so that mistake
 * cannot hide. A real device now comes back with its adapter's ceilings —
 * `requiredLimitsFor` asks for them — which is exactly why a stub that agreed
 * with its adapter would prove nothing.
 */
export function deviceLimits() {
  return {
    maxTextureDimension2D: 201,
    maxTextureDimension3D: 202,
    maxTextureArrayLayers: 203,
    maxStorageBufferBindingSize: 204,
    maxUniformBufferBindingSize: 205,
    maxBindGroups: 206,
    maxColorAttachments: 207,
    maxComputeWorkgroupSizeX: 208,
    maxComputeWorkgroupSizeY: 209,
    maxComputeWorkgroupSizeZ: 210,
    maxComputeInvocationsPerWorkgroup: 211,
    maxComputeWorkgroupsPerDimension: 212,
    minUniformBufferOffsetAlignment: 213,
    minStorageBufferOffsetAlignment: 214,
  };
}

/**
 * A `GPUBuffer` as `createBuffer` answers one.
 *
 * The three members a real one reports back — `label`, `size` and `usage` — are
 * read off the descriptor rather than stored beside it, because that is what a
 * `GPUBuffer` does and because a check reading them back is then reading what
 * was actually *asked for*. `label` defaults to `''` for the same reason: a
 * descriptor with no label produces a buffer whose label is the empty string,
 * which is why WebGPU cannot tell `None` from `Some("")`.
 *
 * THE MAP IS SETTABLE AFTER THE FACT — `mapRejects`, `rangeThrows` and
 * `mapDefers` are mutable members rather than constructor options, because the
 * check that needs them only has the buffer once a `CreateBuffer` has been
 * replayed through the device. A test reaches for
 * `replayer.buffers.get(handle)` and sets one before the `RequestReadback` goes
 * past. All three default to the ordinary path: a map that resolves at once.
 *
 * IT MODELS `mapState` AND WHAT `unmap()` DOES TO A MAP IN FLIGHT, because that
 * is the whole of the interaction a destroyed readback runs into and a stub that
 * left it out would agree with any replayer at all. Two specified steps, and
 * only those: `unmap()` rejects a pending map with an `AbortError`, and
 * `getMappedRange` on a buffer whose mapping is gone throws.
 *
 * @param {{ label?: string, size: number, usage: number }} desc
 */
export function stubBuffer(desc) {
  const buffer = {
    label: desc.label ?? '',
    size: desc.size,
    usage: desc.usage,
    /** How many times the replayer destroyed it. */
    destroys: 0,
    destroy() {
      buffer.destroys += 1;
    },
    /** @type {unknown} What `mapAsync` rejects with, or `null` to resolve. */
    mapRejects: null,
    /** @type {unknown} What `getMappedRange` throws, or `null` to answer bytes. */
    rangeThrows: null,
    /**
     * Whether `mapAsync` hands back a promise that stays pending until the test
     * settles it with {@link settleMap}, rather than one already resolved.
     *
     * The only way to express "a command arrived while the map was still out",
     * which no amount of awaiting can produce from a promise that is resolved
     * before the replayer even sees it.
     */
    mapDefers: false,
    /**
     * Settles the deferred map, or `null` when none is out.
     *
     * @type {((rejection?: unknown) => void) | null}
     */
    settleMap: null,
    /** Whether a map has resolved and nothing has unmapped it since. */
    mapped: false,
    /** @type {{ mode: number, offset: number, size: number }[]} Every map asked for. */
    maps: [],
    /** How many times the replayer unmapped it. */
    unmaps: 0,
    /**
     * @param {number} mode
     * @param {number} offset
     * @param {number} size
     */
    mapAsync(mode, offset, size) {
      buffer.maps.push({ mode, offset, size });
      if (buffer.mapRejects !== null) return Promise.reject(buffer.mapRejects);
      if (!buffer.mapDefers) {
        buffer.mapped = true;
        return Promise.resolve();
      }
      return new Promise((resolve, reject) => {
        buffer.settleMap = (rejection) => {
          buffer.settleMap = null;
          if (rejection === undefined) {
            buffer.mapped = true;
            resolve(undefined);
          } else {
            reject(rejection);
          }
        };
      });
    },
    /**
     * The mapped bytes, as an `ArrayBuffer` — which is what a real
     * `getMappedRange` answers and what the replayer's `.slice(0)` copies.
     * Filled with a value per byte so a check reading them back is reading this
     * range rather than a zeroed allocation of the right length.
     *
     * @param {number} offset
     * @param {number} size
     */
    getMappedRange(offset, size) {
      if (buffer.rangeThrows !== null) throw buffer.rangeThrows;
      if (!buffer.mapped) {
        throw new Error('getMappedRange on a buffer that is not mapped');
      }
      const bytes = new Uint8Array(size);
      for (let i = 0; i < size; i += 1) bytes[i] = (offset + i) % 251;
      return bytes.buffer;
    },
    unmap() {
      buffer.unmaps += 1;
      buffer.mapped = false;
      // `unmap()`'s first specified step, and the reason a readback destroyed
      // while its map was out used to reach `take_error`. The words are the ones
      // Chromium rejects with, so a check reading the reason back is reading what
      // a browser would really have said.
      buffer.settleMap?.(
        new DOMException(
          "Failed to execute 'mapAsync' on 'GPUBuffer': " +
            'Buffer was unmapped before mapping was resolved.',
          'AbortError'
        )
      );
    },
  };
  return buffer;
}

/**
 * A `GPUQuerySet` as `createQuerySet` answers one.
 *
 * `label`, `type` and `count` are read off the descriptor for
 * {@link stubBuffer}'s reason — they are the three members a real `GPUQuerySet`
 * reports back, so a check reading them is reading what was asked for.
 *
 * @param {{ label?: string, type: string, count: number }} desc
 */
export function stubQuerySet(desc) {
  const set = {
    label: desc.label ?? '',
    type: desc.type,
    count: desc.count,
    /** How many times the replayer destroyed it. */
    destroys: 0,
    destroy() {
      set.destroys += 1;
    },
  };
  return set;
}

/**
 * A `GPUTextureView` as `createView` answers one.
 *
 * `label` is read off the descriptor for {@link stubBuffer}'s reason. `of` is
 * **not** a `GPUTextureView` member and could not be: WebGPU gives a view no way
 * back to its texture at all, which is why "a view of *that* image" is a claim
 * only a stub can check and why the browser gate checks something else instead.
 *
 * @param {{ label?: string }} desc
 * @param {object} texture The `GPUTexture` whose `createView` made it.
 */
export function stubTextureView(desc, texture) {
  return { label: desc.label ?? '', of: texture };
}

/**
 * A `GPUTexture` as `createTexture` answers one.
 *
 * The members a real one reports back are read off the descriptor rather than
 * stored beside it, for {@link stubBuffer}'s reason — and there are nine of them
 * rather than three, which is what makes the image checks below able to compare
 * what came back against what was asked for field by field.
 *
 * `views` is the descriptor list `createView` was handed, in order. It is the
 * only place the sentinel resolution is visible: an absent `mipLevelCount` and a
 * present one are two different objects here, and `deepStrictEqual` can tell.
 *
 * @param {{ label?: string, dimension: string, format: string,
 *           mipLevelCount: number, sampleCount: number, usage: number,
 *           size: { width: number, height: number,
 *                   depthOrArrayLayers: number } }} desc
 */
export function stubTexture(desc) {
  const texture = {
    label: desc.label ?? '',
    width: desc.size.width,
    height: desc.size.height,
    depthOrArrayLayers: desc.size.depthOrArrayLayers,
    mipLevelCount: desc.mipLevelCount,
    sampleCount: desc.sampleCount,
    dimension: desc.dimension,
    format: desc.format,
    usage: desc.usage,
    /** How many times the replayer destroyed it. */
    destroys: 0,
    /** @type {object[]} Every `GPUTextureViewDescriptor` it was handed. */
    views: [],
    destroy() {
      texture.destroys += 1;
    },
    /** @param {{ label?: string }} viewDesc */
    createView(viewDesc) {
      texture.views.push(viewDesc);
      return stubTextureView(viewDesc, texture);
    },
  };
  return texture;
}

/**
 * A `GPUSampler` as `createSampler` answers one.
 *
 * **Two members, and one of them is not a `GPUSampler`'s.** A real one reports
 * its `label` and nothing else — no filters, no address modes, no clamps — which
 * is why every claim about a sampler's descriptor here is made against
 * `device.createdSamplers` rather than against what came back. `of` is the
 * descriptor it was made from, kept for the checks that need to say *which*
 * sampler a table holds, exactly as {@link stubTextureView}'s is and with the
 * same caveat: no browser offers it.
 *
 * @param {{ label?: string }} desc
 */
export function stubSampler(desc) {
  return { label: desc.label ?? '', of: desc };
}

/**
 * A `GPUBindGroupLayout` as `createBindGroupLayout` answers one.
 *
 * {@link stubSampler}'s shape and for its reason: a real one reports its `label`
 * and nothing else — not its entries, not their bindings, not their visibility —
 * so every claim about a layout's descriptor below is made against
 * `device.createdLayouts` rather than against what came back. `of` is the
 * descriptor it was made from, kept for the checks that need to say *which*
 * layout a table holds, with the same caveat: no browser offers it.
 *
 * @param {{ label?: string }} desc
 */
export function stubBindGroupLayout(desc) {
  return { label: desc.label ?? '', of: desc };
}

/**
 * A `GPUBindGroup` as `createBindGroup` answers one.
 *
 * {@link stubBindGroupLayout}'s shape and for its reason: a real one reports its
 * `label` and nothing else — not its layout, not its entries — so every claim
 * about a group's descriptor below is made against `device.createdBindGroups`
 * rather than against what came back. `of` is the descriptor it was made from,
 * kept for the checks that need to say *which* group a table holds, with the same
 * caveat: no browser offers it.
 *
 * @param {{ label?: string }} desc
 */
export function stubBindGroup(desc) {
  return { label: desc.label ?? '', of: desc };
}

/**
 * A `GPUPipelineLayout` as `createPipelineLayout` answers one.
 *
 * {@link stubBindGroupLayout}'s shape and for its reason: a real one reports its
 * `label` and nothing else — not its bind-group layouts, not its push-constant
 * ranges (WebGPU has none) — so every claim about a pipeline layout's descriptor
 * below is made against `device.createdPipelineLayouts` rather than against what
 * came back. `of` is the descriptor it was made from.
 *
 * @param {{ label?: string }} desc
 */
export function stubPipelineLayout(desc) {
  return { label: desc.label ?? '', of: desc };
}

/**
 * A `GPUComputePipeline` as `createComputePipeline` answers one.
 *
 * {@link stubPipelineLayout}'s shape, with one addition: a real
 * `GPUComputePipeline` answers `getBindGroupLayout(n)` — the derived layout a
 * genuinely-built pipeline can hand back, which no other object here has — so the
 * stub carries it too, and the browser gate is what actually calls it. `of` is
 * the `GPUComputePipelineDescriptor` it was made from, kept for the checks that
 * need to say *what* the pipeline was built with — including the one that matters
 * most: that it carries no workgroup-size member at all.
 *
 * @param {{ label?: string }} desc
 */
export function stubComputePipeline(desc) {
  return {
    label: desc.label ?? '',
    of: desc,
    getBindGroupLayout: (index) => ({ label: `derived ${index}` }),
  };
}

/**
 * A `GPURenderPipeline` as `createRenderPipeline` answers one.
 *
 * {@link stubComputePipeline}'s shape for the same reason: a real one reports its
 * `label` and answers `getBindGroupLayout(n)`, the derived layout only a
 * genuinely-built pipeline can hand back. `of` is the `GPURenderPipelineDescriptor`
 * it was made from, kept for the checks that need to say *what* the pipeline was
 * built with — the empty `vertex.buffers`, the omitted or present `fragment`, the
 * depth-stencil with no `stencilReference`.
 *
 * @param {{ label?: string }} desc
 */
export function stubRenderPipeline(desc) {
  return {
    label: desc.label ?? '',
    of: desc,
    getBindGroupLayout: (index) => ({ label: `derived ${index}` }),
  };
}

/**
 * A `GPUShaderModule` as `createShaderModule` answers one.
 *
 * {@link stubSampler}'s shape and for its reason: a real one reports its `label`,
 * so every claim about *what was compiled* is made against
 * `device.createdShaderModules` rather than against what came back. `of` is the
 * descriptor it was made from. `getCompilationInfo` is here because a
 * `GPUShaderModule` really has one and the browser gate reads it — the stub
 * answers "no messages", which is what a clean compile reports; this file's job
 * is the descriptor the replayer builds, and the browser's is whether the code
 * compiles.
 *
 * @param {{ label?: string }} desc
 */
export function stubShaderModule(desc) {
  return {
    label: desc.label ?? '',
    of: desc,
    getCompilationInfo: async () => ({ messages: [] }),
  };
}

/**
 * A `GPURenderPassEncoder` as `beginRenderPass` answers one, recording every
 * `setPipeline`, `setBindGroup` and `draw` it is handed.
 *
 * The draw arms have no reply and no browser object to read back — a bound
 * pipeline or a draw leaves nothing on the device's error channel when it
 * succeeds — so what a check reads is the call the replayer made: `setPipelines`
 * is the pipelines passed to `setPipeline`, `setBindGroups` the
 * `{ slot, group, dynamicOffsets }` triples, and `draws` the four counts the
 * replayer computed from a `Draw`'s two ranges. `ended` counts `end` so a pass
 * left open is visible.
 */
export function stubRenderPass() {
  const pass = {
    /** @type {object[]} The pipelines `setPipeline` was handed, in order. */
    setPipelines: [],
    /**
     * @type {Array<{ slot: number, group: object, dynamicOffsets: number[] }>}
     *   Every `setBindGroup`, in order.
     */
    setBindGroups: [],
    /**
     * @type {Array<{ vertexCount: number, instanceCount: number,
     *   firstVertex: number, firstInstance: number }>} Every `draw`, in order.
     */
    draws: [],
    /**
     * @type {Array<{ x: number, y: number, width: number, height: number,
     *   minDepth: number, maxDepth: number }>} Every `setViewport`, in order.
     */
    viewports: [],
    /**
     * @type {Array<{ x: number, y: number, width: number, height: number }>}
     *   Every `setScissorRect`, in order.
     */
    scissors: [],
    /** @type {number[]} Every `setStencilReference`, in order. */
    stencilReferences: [],
    /**
     * @type {Array<{ buffer: object, format: string, offset: number }>} Every
     *   `setIndexBuffer`, in order.
     */
    indexBuffers: [],
    /**
     * @type {Array<{ indexCount: number, instanceCount: number,
     *   firstIndex: number, baseVertex: number, firstInstance: number }>} Every
     *   `drawIndexed`, in order.
     */
    indexedDraws: [],
    /**
     * @type {Array<{ buffer: object, offset: number }>} Every `drawIndirect`, in
     *   order — one entry per unrolled single-draw call.
     */
    indirectDraws: [],
    /**
     * @type {Array<{ buffer: object, offset: number }>} Every
     *   `drawIndexedIndirect`, in order — one entry per unrolled single-draw call.
     */
    indexedIndirectDraws: [],
    ended: 0,
    /** @param {object} pipeline */
    setPipeline(pipeline) {
      pass.setPipelines.push(pipeline);
    },
    /**
     * @param {number} slot
     * @param {object} group
     * @param {number[]} dynamicOffsets
     */
    setBindGroup(slot, group, dynamicOffsets) {
      pass.setBindGroups.push({ slot, group, dynamicOffsets });
    },
    /**
     * @param {number} vertexCount
     * @param {number} instanceCount
     * @param {number} firstVertex
     * @param {number} firstInstance
     */
    draw(vertexCount, instanceCount, firstVertex, firstInstance) {
      pass.draws.push({
        vertexCount,
        instanceCount,
        firstVertex,
        firstInstance,
      });
    },
    /**
     * @param {number} x
     * @param {number} y
     * @param {number} width
     * @param {number} height
     * @param {number} minDepth
     * @param {number} maxDepth
     */
    setViewport(x, y, width, height, minDepth, maxDepth) {
      pass.viewports.push({ x, y, width, height, minDepth, maxDepth });
    },
    /**
     * @param {number} x
     * @param {number} y
     * @param {number} width
     * @param {number} height
     */
    setScissorRect(x, y, width, height) {
      pass.scissors.push({ x, y, width, height });
    },
    /** @param {number} reference */
    setStencilReference(reference) {
      pass.stencilReferences.push(reference);
    },
    /**
     * @param {object} buffer
     * @param {string} format
     * @param {number} offset
     */
    setIndexBuffer(buffer, format, offset) {
      pass.indexBuffers.push({ buffer, format, offset });
    },
    /**
     * @param {number} indexCount
     * @param {number} instanceCount
     * @param {number} firstIndex
     * @param {number} baseVertex
     * @param {number} firstInstance
     */
    drawIndexed(
      indexCount,
      instanceCount,
      firstIndex,
      baseVertex,
      firstInstance
    ) {
      pass.indexedDraws.push({
        indexCount,
        instanceCount,
        firstIndex,
        baseVertex,
        firstInstance,
      });
    },
    /**
     * @param {object} buffer
     * @param {number} offset
     */
    drawIndirect(buffer, offset) {
      pass.indirectDraws.push({ buffer, offset });
    },
    /**
     * @param {object} buffer
     * @param {number} offset
     */
    drawIndexedIndirect(buffer, offset) {
      pass.indexedIndirectDraws.push({ buffer, offset });
    },
    /** @param {string} label */
    pushDebugGroup(label) {
      pass.debugGroups.push(label);
    },
    popDebugGroup() {
      pass.poppedGroups += 1;
    },
    /** @param {string} label */
    insertDebugMarker(label) {
      pass.debugMarkers.push(label);
    },
    /** @type {string[]} Every `pushDebugGroup` label, in order. */
    debugGroups: [],
    /** @type {number} How many `popDebugGroup` calls it took. */
    poppedGroups: 0,
    /** @type {string[]} Every `insertDebugMarker` label, in order. */
    debugMarkers: [],
    end() {
      pass.ended += 1;
    },
  };
  return pass;
}

/**
 * A `GPUComputePassEncoder` as `beginComputePass` answers one, recording every
 * `setPipeline`, `setBindGroup` and `dispatchWorkgroups` it is handed.
 *
 * {@link stubRenderPass}'s compute twin and for its reason: the dispatch arms
 * have no reply and no browser object to read back, so what a check reads is the
 * call the replayer made. `setPipelines` is the pipelines passed to
 * `setPipeline`, `setBindGroups` the `{ slot, group, dynamicOffsets }` triples
 * (proving the generalized bind arm reaches a compute pass), and `dispatches`
 * the `{ x, y, z }` workgroup counts. `ended` counts `end` so a pass left open is
 * visible.
 */
export function stubComputePass() {
  const pass = {
    /** @type {object[]} The pipelines `setPipeline` was handed, in order. */
    setPipelines: [],
    /**
     * @type {Array<{ slot: number, group: object, dynamicOffsets: number[] }>}
     *   Every `setBindGroup`, in order.
     */
    setBindGroups: [],
    /**
     * @type {Array<{ x: number, y: number, z: number }>} Every
     *   `dispatchWorkgroups`, in order.
     */
    dispatches: [],
    ended: 0,
    /** @param {object} pipeline */
    setPipeline(pipeline) {
      pass.setPipelines.push(pipeline);
    },
    /**
     * @param {number} slot
     * @param {object} group
     * @param {number[]} dynamicOffsets
     */
    setBindGroup(slot, group, dynamicOffsets) {
      pass.setBindGroups.push({ slot, group, dynamicOffsets });
    },
    /**
     * @param {number} x
     * @param {number} y
     * @param {number} z
     */
    dispatchWorkgroups(x, y, z) {
      pass.dispatches.push({ x, y, z });
    },
    /**
     * @param {object} buffer
     * @param {number} offset
     */
    dispatchWorkgroupsIndirect(buffer, offset) {
      pass.indirectDispatches.push({ buffer, offset });
    },
    /**
     * @type {Array<{ buffer: object, offset: number }>} Every
     *   `dispatchWorkgroupsIndirect`, in order.
     */
    indirectDispatches: [],
    /** @param {string} label */
    pushDebugGroup(label) {
      pass.debugGroups.push(label);
    },
    popDebugGroup() {
      pass.poppedGroups += 1;
    },
    /** @param {string} label */
    insertDebugMarker(label) {
      pass.debugMarkers.push(label);
    },
    /** @type {string[]} Every `pushDebugGroup` label, in order. */
    debugGroups: [],
    /** @type {number} How many `popDebugGroup` calls it took. */
    poppedGroups: 0,
    /** @type {string[]} Every `insertDebugMarker` label, in order. */
    debugMarkers: [],
    end() {
      pass.ended += 1;
    },
  };
  return pass;
}

/**
 * A `GPUDevice` as `requestDevice()` resolves one: its own features, its own
 * limits, the buffer creation this slice drives, and the error channel WebGPU
 * reports asynchronous failures on.
 *
 * `addEventListener` is not optional and is not a courtesy to the replayer: a
 * `GPUDevice` is an `EventTarget`, `uncapturederror` is the only way a browser
 * says a `createBuffer` was invalid, and a stub without one would let a replayer
 * that stopped listening pass here.
 *
 * @param {string[]} [features]
 * @param {object} [options]
 * @param {unknown} [options.refuseBuffers] What `createBuffer` throws instead of
 *   answering — an allocation failure, which is the one buffer failure WebGPU
 *   raises in the call rather than on the device.
 * @param {unknown} [options.refuseTextures] The same for `createTexture`.
 * @param {unknown} [options.refuseSamplers] The same for `createSampler`.
 * @param {unknown} [options.refuseLayouts] The same for
 *   `createBindGroupLayout`.
 * @param {unknown} [options.refuseGroups] The same for `createBindGroup`.
 * @param {unknown} [options.refuseShaderModules] The same for
 *   `createShaderModule` — which a real WebGPU device does not do for bad WGSL,
 *   but may for an out-of-memory or a device already lost.
 * @param {unknown} [options.refusePipelineLayouts] The same for
 *   `createPipelineLayout`.
 * @param {unknown} [options.refuseComputePipelines] The same for
 *   `createComputePipeline` — which a real WebGPU device does not do for a bad
 *   entry point (that surfaces asynchronously through `uncapturederror`), but may
 *   for an out-of-memory or a device already lost.
 * @param {unknown} [options.refuseQuerySets] The same for `createQuerySet`.
 */
export function stubDevice(
  features = [],
  {
    refuseBuffers,
    refuseTextures,
    refuseSamplers,
    refuseLayouts,
    refuseGroups,
    refuseShaderModules,
    refusePipelineLayouts,
    refuseComputePipelines,
    refuseRenderPipelines,
    refuseQuerySets,
    /** @type {{ message: string, type?: string } | undefined} */
    reportOnBuffers,
  } = {}
) {
  /** @type {(info: { reason: string, message: string }) => void} */
  let resolveLost;
  const device = {
    features: new Set(features),
    limits: deviceLimits(),
    /** @type {object[]} Every `GPUBufferDescriptor` it was handed, in order. */
    created: [],
    /** @type {object[]} Every `GPUTextureDescriptor` it was handed, in order. */
    createdTextures: [],
    /** @type {object[]} Every `GPUSamplerDescriptor` it was handed, in order. */
    createdSamplers: [],
    /**
     * @type {object[]} Every `GPUBindGroupLayoutDescriptor` it was handed, in
     *   order.
     */
    createdLayouts: [],
    /** @type {object[]} Every `GPUBindGroupDescriptor` it was handed, in order. */
    createdGroups: [],
    /**
     * @type {object[]} Every `GPUShaderModuleDescriptor` it was handed, in
     *   order.
     */
    createdShaderModules: [],
    /**
     * @type {object[]} Every `GPUPipelineLayoutDescriptor` it was handed, in
     *   order.
     */
    createdPipelineLayouts: [],
    /**
     * @type {object[]} Every `GPUComputePipelineDescriptor` it was handed, in
     *   order.
     */
    createdComputePipelines: [],
    /**
     * @type {object[]} Every `GPURenderPipelineDescriptor` it was handed, in
     *   order.
     */
    createdRenderPipelines: [],
    /**
     * @type {object[]} Every command encoder `createCommandEncoder` opened,
     *   newest last — each carrying the render pass it last began at `.pass`, so
     *   a draw scenario can read back the calls the replayer made on it.
     */
    createdEncoders: [],
    /** @type {Array<[string, Function]>} */
    listeners: [],
    /**
     * @param {string} type
     * @param {Function} listener
     */
    addEventListener(type, listener) {
      device.listeners.push([type, listener]);
    },
    /**
     * The error scopes `pushErrorScope` has opened and `popErrorScope` has not
     * closed, outermost first.
     *
     * @type {Array<{ filter: string, errors: Array<{ message: string }> }>}
     */
    scopes: [],
    /**
     * Every filter `pushErrorScope` was handed, in order, for the life of the
     * device.
     *
     * A list rather than a count, because the claim a flush's scopes make is not
     * "three were pushed" but "every error the device can report has a scope to
     * land in" — and only the names can say that.
     *
     * @type {string[]}
     */
    pushed: [],
    /**
     * Opens an error scope, refusing a filter `GPUErrorFilter` does not have.
     *
     * Refusing matters: the replayer names its filters as constants, and a stub
     * that accepted any string would let a typo in one of them through as a
     * scope that captures nothing — which looks identical to a scope that
     * caught nothing.
     *
     * @param {string} filter
     */
    pushErrorScope(filter) {
      if (!ERROR_FILTERS.includes(filter)) {
        throw new TypeError(`no GPUErrorFilter is called "${filter}"`);
      }
      device.pushed.push(filter);
      device.scopes.push({ filter, errors: [] });
    },
    /**
     * Closes the innermost scope and answers what it caught, or `null`.
     *
     * The FIRST error rather than all of them, as the specification has it, and
     * a rejection on an empty stack rather than a `null` — an unbalanced pop is
     * the replayer having lost track of its own scopes, and answering "nothing
     * went wrong" for it is how that stays invisible.
     *
     * @returns {Promise<{ message: string } | null>}
     */
    popErrorScope() {
      const scope = device.scopes.pop();
      if (scope === undefined) {
        return Promise.reject(
          new Error('popErrorScope was called with an empty scope stack')
        );
      }
      return Promise.resolve(scope.errors[0] ?? null);
    },
    /**
     * Reports an error the way a browser does: on the device, after the call
     * that caused it has already returned a plausible object.
     *
     * **AND A SCOPE IS EXCLUSIVE, WHICH IS THE HALF THIS STUB EXISTS TO MODEL.**
     * An error the innermost matching scope captures does **not** also reach
     * `uncapturederror`; it reaches the scope instead. A stub that fired the
     * listener regardless would let a replayer that pushed scopes and then
     * dropped what they caught pass every arm in this file, while a real browser
     * stopped reporting device errors altogether.
     *
     * @param {string} message
     * @param {string} [type] Which `GPUErrorFilter` matches it.
     */
    report(message, type = 'validation') {
      for (let i = device.scopes.length - 1; i >= 0; i -= 1) {
        if (device.scopes[i].filter === type) {
          device.scopes[i].errors.push({ message });
          return;
        }
      }
      for (const [kind, listener] of device.listeners) {
        if (kind === 'uncapturederror') listener({ error: { message } });
      }
    },
    /**
     * `GPUDevice.lost`, which every device has and which stays pending for the
     * life of a healthy one.
     *
     * Not optional here for `addEventListener`'s reason: a device that cannot
     * be lost would let a replayer that stopped watching for the one failure
     * nothing else reports pass this file.
     */
    lost: new Promise((resolve) => {
      resolveLost = resolve;
    }),
    /**
     * Kills the device the way a browser does: by resolving `lost` with a
     * `GPUDeviceLostInfo`.
     *
     * @param {string} reason A `GPUDeviceLostReason` — `'unknown'` or
     *   `'destroyed'`.
     * @param {string} message The implementation-defined half.
     */
    lose(reason, message) {
      resolveLost({ reason, message });
    },
    /**
     * @type {Array<{ buffer: object, offset: number, data: Uint8Array }>} Every
     *   `queue.writeBuffer`, in order.
     */
    bufferWrites: [],
    /**
     * The device's single implicit queue. `writeBuffer` records each upload at
     * `device.bufferWrites` so a `WriteBuffer` scenario can read back what the
     * replayer submitted — `Device::write_buffer` is a queue op, not an encoder
     * one.
     */
    queue: {
      /**
       * @param {object} buffer
       * @param {number} offset
       * @param {Uint8Array} data
       */
      writeBuffer(buffer, offset, data) {
        device.bufferWrites.push({ buffer, offset, data });
      },
      /**
       * Records a submission at `device.submissions`.
       *
       * Here because a `QueryResults` submits a command buffer of the
       * replayer's *own* making — WebGPU has no way to read a `GPUQuerySet`, so
       * the read is a resolve, a copy and a map — rather than one a `Submit`
       * command named. A stub without it would make that arm throw, which
       * `Replayer#takeError` says a replay arm must never do.
       *
       * @param {object[]} buffers
       */
      submit(buffers) {
        device.submissions.push(buffers);
      },
    },
    /** @type {object[][]} Every `queue.submit`, in order. */
    submissions: [],
    /** @type {object[]} Every `GPUQuerySetDescriptor`, in order. */
    createdQuerySets: [],
    /** @param {{ label?: string, type: string, count: number }} desc */
    createQuerySet(desc) {
      device.createdQuerySets.push(desc);
      if (refuseQuerySets !== undefined) throw refuseQuerySets;
      return stubQuerySet(desc);
    },
    /** @param {{ label?: string, size: number, usage: number }} desc */
    createBuffer(desc) {
      device.created.push(desc);
      if (refuseBuffers !== undefined) throw refuseBuffers;
      // `reportOnBuffers` IS THE CASE THE BROWSER ACTUALLY HAS, and it is not
      // `refuseBuffers` with a different spelling: WebGPU hands back a
      // `GPUBuffer` for a descriptor it will not honour and reports the reason
      // on the *device*, in the call, which is exactly the error an error scope
      // is there to catch. Refusing throws instead and never reaches one.
      //
      // It carries the error's `type` as well as its text because which scope
      // catches it is the whole question: a buffer too large for the device is
      // an `'out-of-memory'` and a buffer with a nonsense usage is a
      // `'validation'`, and a replayer covering only one of the two would
      // attribute one and silently hand the other back to `uncapturederror`.
      if (reportOnBuffers !== undefined) {
        device.report(reportOnBuffers.message, reportOnBuffers.type);
      }
      return stubBuffer(desc);
    },
    /** @param {object} desc */
    createTexture(desc) {
      device.createdTextures.push(desc);
      if (refuseTextures !== undefined) throw refuseTextures;
      return stubTexture(desc);
    },
    /** @param {object} desc */
    createSampler(desc) {
      device.createdSamplers.push(desc);
      if (refuseSamplers !== undefined) throw refuseSamplers;
      return stubSampler(desc);
    },
    /** @param {object} desc */
    createBindGroupLayout(desc) {
      device.createdLayouts.push(desc);
      if (refuseLayouts !== undefined) throw refuseLayouts;
      return stubBindGroupLayout(desc);
    },
    /** @param {object} desc */
    createBindGroup(desc) {
      device.createdGroups.push(desc);
      if (refuseGroups !== undefined) throw refuseGroups;
      return stubBindGroup(desc);
    },
    /** @param {object} desc */
    createShaderModule(desc) {
      device.createdShaderModules.push(desc);
      if (refuseShaderModules !== undefined) throw refuseShaderModules;
      return stubShaderModule(desc);
    },
    /** @param {object} desc */
    createPipelineLayout(desc) {
      device.createdPipelineLayouts.push(desc);
      if (refusePipelineLayouts !== undefined) throw refusePipelineLayouts;
      return stubPipelineLayout(desc);
    },
    /** @param {object} desc */
    createComputePipeline(desc) {
      device.createdComputePipelines.push(desc);
      if (refuseComputePipelines !== undefined) throw refuseComputePipelines;
      return stubComputePipeline(desc);
    },
    /** @param {object} desc */
    createRenderPipeline(desc) {
      device.createdRenderPipelines.push(desc);
      if (refuseRenderPipelines !== undefined) throw refuseRenderPipelines;
      return stubRenderPipeline(desc);
    },
    /**
     * A `GPUCommandEncoder` whose `beginRenderPass` hands back a
     * {@link stubRenderPass} and keeps it at `.pass`, whose `beginComputePass`
     * hands back a {@link stubComputePass} at `.computePass`, and whose
     * `copyBufferToBuffer` records the call at `.bufferCopies` — each for a check
     * to read.
     *
     * @param {{ label?: string }} [desc]
     */
    createCommandEncoder(desc) {
      const encoder = {
        label: desc?.label ?? '',
        /** @type {object[]} Every `GPURenderPassDescriptor`, in order. */
        beganPasses: [],
        /** @type {object|null} The render pass it last began. */
        pass: null,
        /** @type {object[]} Every `GPUComputePassDescriptor`, in order. */
        beganComputePasses: [],
        /** @type {object|null} The compute pass it last began. */
        computePass: null,
        /**
         * @type {Array<{ src: object, srcOffset: number, dst: object,
         *   dstOffset: number, size: number }>} Every `copyBufferToBuffer`.
         */
        bufferCopies: [],
        /**
         * @type {Array<{ source: object, destination: object, size: object }>}
         *   Every `copyBufferToTexture`.
         */
        bufferToImageCopies: [],
        /**
         * @type {Array<{ source: object, destination: object, size: object }>}
         *   Every `copyTextureToBuffer` — the readback direction, whose
         *   `source` is the texture and `destination` the buffer layout.
         */
        imageToBufferCopies: [],
        /**
         * @type {Array<{ source: object, destination: object, size: object }>}
         *   Every `copyTextureToTexture`.
         */
        imageCopies: [],
        /**
         * @type {Array<{ buffer: object, offset: number, size: number }>} Every
         *   `clearBuffer`.
         */
        bufferFills: [],
        /** @param {object} passDesc */
        beginRenderPass(passDesc) {
          encoder.beganPasses.push(passDesc);
          encoder.pass = stubRenderPass();
          return encoder.pass;
        },
        /** @param {object} passDesc */
        beginComputePass(passDesc) {
          encoder.beganComputePasses.push(passDesc);
          encoder.computePass = stubComputePass();
          return encoder.computePass;
        },
        /**
         * @param {object} src
         * @param {number} srcOffset
         * @param {object} dst
         * @param {number} dstOffset
         * @param {number} size
         */
        copyBufferToBuffer(src, srcOffset, dst, dstOffset, size) {
          encoder.bufferCopies.push({ src, srcOffset, dst, dstOffset, size });
        },
        /**
         * @param {object} source A `GPUImageCopyBuffer`.
         * @param {object} destination A `GPUImageCopyTexture`.
         * @param {object} size A `GPUExtent3D`.
         */
        copyBufferToTexture(source, destination, size) {
          encoder.bufferToImageCopies.push({ source, destination, size });
        },
        /**
         * @param {object} source A `GPUImageCopyTexture`.
         * @param {object} destination A `GPUImageCopyBuffer`.
         * @param {object} size A `GPUExtent3D`.
         */
        copyTextureToBuffer(source, destination, size) {
          encoder.imageToBufferCopies.push({ source, destination, size });
        },
        /**
         * @param {object} source A `GPUImageCopyTexture`.
         * @param {object} destination A `GPUImageCopyTexture`.
         * @param {object} size A `GPUExtent3D`.
         */
        copyTextureToTexture(source, destination, size) {
          encoder.imageCopies.push({ source, destination, size });
        },
        /**
         * @param {object} buffer
         * @param {number} offset
         * @param {number} size
         */
        clearBuffer(buffer, offset, size) {
          encoder.bufferFills.push({ buffer, offset, size });
        },
        /**
         * @type {Array<{ set: object, firstQuery: number, queryCount: number,
         *   dst: object, dstOffset: number }>} Every `resolveQuerySet`, in
         *   order. There is no `resetQuerySet` beside it and cannot be: WebGPU
         *   has no such call, which is what makes the seam's reset a no-op.
         */
        queryResolves: [],
        /**
         * @param {object} set
         * @param {number} firstQuery
         * @param {number} queryCount
         * @param {object} dst
         * @param {number} dstOffset
         */
        resolveQuerySet(set, firstQuery, queryCount, dst, dstOffset) {
          encoder.queryResolves.push({
            set,
            firstQuery,
            queryCount,
            dst,
            dstOffset,
          });
        },
        /** A finished command buffer, for the submits `QueryResults` makes. */
        finish() {
          return { of: encoder };
        },
        /** @type {string[]} Every `pushDebugGroup` label, in order. */
        debugGroups: [],
        /** @type {number} How many `popDebugGroup` calls it took. */
        poppedGroups: 0,
        /** @type {string[]} Every `insertDebugMarker` label, in order. */
        debugMarkers: [],
        /** @param {string} label */
        pushDebugGroup(label) {
          encoder.debugGroups.push(label);
        },
        popDebugGroup() {
          encoder.poppedGroups += 1;
        },
        /** @param {string} label */
        insertDebugMarker(label) {
          encoder.debugMarkers.push(label);
        },
      };
      device.createdEncoders.push(encoder);
      return encoder;
    },
  };
  return device;
}

/**
 * An adapter that opens devices and records what it was asked for.
 *
 * `requests` is what says the descriptor this replayer built is the one WebGPU
 * would want — the feature *names*, which is the half of the mapping the reply
 * comparisons cannot see.
 *
 * @param {object} [options]
 * @param {string[]} [options.features] `GPUFeatureName`s the adapter has.
 * @param {object} [options.device] What `requestDevice` resolves to.
 * @param {unknown} [options.refuse] What it rejects with instead.
 */
export function openingAdapter({ features = [], device, refuse } = {}) {
  const adapter = {
    info: { vendor: 'crcbl', device: 'stub' },
    features: new Set(features),
    limits: stubLimits(),
    /** @type {object[]} */
    requests: [],
    async requestDevice(desc) {
      adapter.requests.push(desc);
      if (refuse !== undefined) throw refuse;
      return device ?? stubDevice();
    },
  };
  return adapter;
}

/**
 * Enumerates `adapter`, then replays `command` and lets the answer settle.
 *
 * The two-step is the seam's own shape and not test scaffolding: a device
 * request names an adapter by the id an *enumeration* gave it, so a replayer
 * that had never enumerated has nothing to open. The enumeration's own reply is
 * cleared in between so what comes back is the device answer alone — a `clear`
 * a page would only ever do once wasm had taken the bytes.
 *
 * @param {object} adapter
 * @param {object} command
 * @param {bigint} sequence
 */
export async function openDevice(adapter, command, sequence) {
  const replayer = new Replayer({ gpu: stubGpu(async () => adapter) });
  replayer.replay(frameOf(FROM_FIXTURE.enumerate, 0n));
  await settle();
  replayer.clear();
  replayer.replay(frameOf(command, sequence));
  await settle();
  return replayer;
}

/**
 * A replayer that has enumerated one adapter and holds the fixture's surface.
 *
 * **Neither is what the query reads**, and that is deliberate rather than left
 * over: the command carries no ids, so this replayer's surface table and adapter
 * list are not consulted when it is answered. The two-step is here so the
 * checks below run against the state a real page is in, and the bare replayer a
 * few checks further down is what says the answer does not depend on it.
 * The enumeration's reply is cleared in between, so what comes back afterwards
 * is the capability answer alone.
 *
 * @param {object} [options]
 * @param {string} [options.canvasFormat] What the stub browser prefers.
 */
/**
 * A replayer with a device open, which is what every creation below needs.
 *
 * The enumeration and the device request are the fixture's own, and their
 * replies are cleared in between so that what a check then reads out of the
 * buffer is its own command's doing. `create_buffer`, `create_image` and
 * `create_image_view` are all *device* methods, so this two-step is the seam's
 * shape rather than scaffolding: a creation arriving before the device has
 * opened is a real case and each has its own check below.
 *
 * @param {object} [options]
 * @param {object} [options.device] What `requestDevice` resolves to.
 */
export async function readyWithDevice({ device = stubDevice() } = {}) {
  const adapter = openingAdapter({ device });
  const replayer = await openDevice(adapter, FROM_FIXTURE.requestDevice, 20n);
  replayer.clear();
  return { replayer, device };
}

export async function readyForCaps({ canvasFormat } = {}) {
  const gpu = stubGpu(async () => openingAdapter(), { canvasFormat });
  const canvases = new Map([
    [FROM_FIXTURE.createSurface.canvasId, stubCanvas('caps')],
  ]);
  const replayer = new Replayer({ gpu, canvases });
  replayer.replay(frameOf(FROM_FIXTURE.enumerate, 0n));
  await settle();
  replayer.replay(frameOf(FROM_FIXTURE.createSurface, 1n));
  replayer.clear();
  return { replayer, gpu };
}

/**
 * How long a whole `SurfaceCapsFailed` reply is, for a given reason.
 *
 * The header, the tag, the sequence, the reason's length prefix and its bytes,
 * and the cause. What it is for is the buffer *around* the reply: a writer that
 * left a half-written record behind before answering would produce a longer
 * buffer holding one decodable reply, and every check that decodes the first
 * reply would still pass.
 *
 * @param {string} reason
 */
export function failureReplyBytes(reason) {
  return 10 + 1 + 8 + 4 + new TextEncoder().encode(reason).length + 1;
}

/**
 * @param {number} index
 * @param {number} generation
 */
export function handle(index, generation) {
  return { index, generation };
}
