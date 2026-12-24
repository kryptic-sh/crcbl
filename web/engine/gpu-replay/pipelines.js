// Shader-module, pipeline-layout, compute-pipeline, and graphics-pipeline
// creation and destruction handlers for `Replayer`.

import { webgpuTextureFormatFor } from './format.js';
import {
  BLEND_FACTOR,
  BLEND_OPERATION,
  COLOR_WRITE_BIT,
  CULL_MODE,
  FRONT_FACE,
  PRIMITIVE_TOPOLOGY,
  STENCIL_OPERATION,
} from './pipeline-state.js';
import { SAMPLER_COMPARE_FUNCTION } from './sampler.js';

/**
 * Creates a shader module on the open device and files it under the handle wasm
 * allocated.
 *
 * `createBuffer`'s shape — synchronous, no reply, every failure into
 * `Replayer#takeError` — for a descriptor that carries **four artifacts
 * and this backend consumes exactly one**. `spirv`, `msl` and `dxil` are fields
 * of the command because the encoding is the seam's, but a WebGPU backend has
 * no path for any of them — naga cannot take the `DrawParameters` SPIR-V this
 * engine ships — so `crcbl-webgpu`'s device sends them empty and `wgsl` is the
 * only field read here. Two of its states are decided before the browser is
 * asked, and one is left to the browser exactly as `createBuffer` leaves an
 * allocation failure:
 *
 *   * **`wgsl` is `null` — refused, by name.** A module carrying no WGSL is
 *     `ShaderModuleDesc::unusable` for this backend, and this is the same
 *     synchronous refusal `createBuffer` makes for a usage WebGPU has no bit
 *     for: the two quieter answers are worse. Building an empty module would
 *     file a shader no pipeline can use under the handle, and every pipeline
 *     naming it would then fail with the reason nowhere near the creation.
 *   * **`wgsl` is `''` — built.** An empty WGSL module is *valid* — one with no
 *     entry points — and must not be confused with `null`; refusing it would
 *     turn a real, if useless, module into a failure the seam does not have.
 *   * **`wgsl` is source that will not compile — built anyway, and NOT inspected
 *     here.** `createShaderModule` never throws for bad WGSL: WebGPU hands back
 *     a `GPUShaderModule` regardless and reports compilation errors through the
 *     async `getCompilationInfo()`, with some but not all also reaching
 *     `uncapturederror`. Inspecting compilation info would mean deferring this
 *     creation to a promise — the machinery `enumerateAdapters` needs and the
 *     whole buffer/image/sampler family deliberately does without — for a
 *     failure that already has a home: a bad shader fails at pipeline creation,
 *     and the device's `uncapturederror` listener (`requestDevice`) feeds the
 *     same queue a `createBuffer` throw does. So this leaves it there rather
 *     than growing an async path the seam answers positionally.
 *     `web/tools/browser-e2e.mjs` is where `getCompilationInfo()` *is* read —
 *     off a known-good module, to prove compilation ran clean, which is the
 *     browser's job and not this replay's.
 *
 * @param {object} state The replayer's mutable state.
 * @param {bigint} sequence
 * @param {{ module: { index: number, generation: number },
 *           label: string | null, spirv: number[], wgsl: string | null,
 *           msl: string | null,
 *           dxil: { entryPoint: string, container: Uint8Array }[] }} command
 */
export function createShaderModule(state, sequence, command) {
  const named = `shader module ${command.module.index}.${command.module.generation} (command ${sequence})`;
  if (!state.device) {
    state.errors.push(`${named} was created before any device opened`);
    return;
  }
  if (command.wgsl === null) {
    // Named the way `ShaderModuleDesc::unusable` names it: which formats were
    // offered and which this backend needed. `spirv`/`msl`/`dxil` are the ones
    // it was given and cannot use; WGSL is the one it needed and did not get.
    const offered = [];
    if (command.spirv.length > 0) offered.push('SPIR-V');
    if (command.msl !== null) offered.push('MSL');
    if (command.dxil.length > 0) offered.push('DXIL');
    const given = offered.length > 0 ? offered.join(' and ') : 'nothing';
    state.errors.push(
      `${named} was given ${given}, but this backend can only compile WGSL and the module carried none`
    );
    return;
  }
  let module;
  try {
    module = state.device.createShaderModule({
      // No label rather than an empty one, as `createBuffer` passes it.
      ...(command.label === null ? {} : { label: command.label }),
      code: command.wgsl,
    });
  } catch (error) {
    state.errors.push(`${named} could not be created: ${String(error)}`);
    return;
  }
  state.shaderModules.insert(command.module, module);
}

/**
 * Lets go of a shader module.
 *
 * **LETTING GO IS THE WHOLE OF THE RELEASE**, as it is for a sampler, a view, a
 * layout and a bind group: a `GPUShaderModule` has no `destroy()` — it holds no
 * allocation of its own — so there is nothing to call.
 *
 * A destroy naming nothing live is a no-op in both of its ways — an empty slot
 * and a stale generation — exactly as every other destroy here, because
 * `HandleTable#remove` answers `undefined` for both. This is the destroy
 * `crcbl-render` leans on hardest, so the stale-generation no-op matters: it
 * pre-allocates the handle, destroys it, and only then applies `?`, so the id
 * may name a module whose creation failed and whose index has since been reused.
 *
 * @param {object} state The replayer's mutable state.
 * @param {{ module: { index: number, generation: number } }} command
 */
export function destroyShaderModule(state, command) {
  state.shaderModules.remove(command.module);
}

/**
 * Creates a pipeline layout on the open device and files it under the handle
 * wasm allocated.
 *
 * `createBindGroup`'s shape once more — synchronous, no reply, every failure
 * into `Replayer#takeError` — and the second creation that reads the
 * `state.bindGroupLayouts` table: a pipeline layout is built from the
 * bind-group layouts a shader's `@group(n)` will index. Two things are refused
 * rather than smoothed over, each because the seam can say it and WebGPU
 * cannot.
 *
 *   * **a `Some` `pushConstants`** — a push-constant range. **WebGPU has no push
 *     constants at all**: WGSL cannot express one, so `Features::PUSH_CONSTANTS`
 *     is on the never-set list in `features.js` and there is no
 *     `GPUPipelineLayout` member to carry a range. This is the case
 *     `crcbl_hal::Device::create_pipeline_layout`'s own docs single out — it
 *     *must fail loudly rather than dropping the writes later* — because a
 *     layout accepted with the range silently discarded produces a pipeline
 *     whose per-draw constants go nowhere, and the failure surfaces at whatever
 *     shader reads them rather than at the creation. So it is refused here,
 *     before the browser is asked, exactly as `createBuffer` refuses
 *     `BufferUsage::DEVICE_ADDRESS` and `createBindGroupLayout` refuses a
 *     `VARIABLE_COUNT` entry.
 *   * **a set handle that resolves to nothing** — a bind-group layout never
 *     created, one already destroyed, or one at a generation the slot has moved
 *     past. A handle carries no kind, so this is `createImageView`'s judgement
 *     applied to the pipeline-layout's set list: the miss names *which set
 *     index* could not be resolved, and returns rather than throwing, because a
 *     pipeline layout naming a stale layout is a far side that got its ordering
 *     wrong mid-frame and taking the frame down would abandon every command
 *     after it.
 *
 * **THE SET LIST KEEPS ITS ORDER**, which is `gpu-stream.js`'s doing and this
 * loop's to preserve: `bindGroupLayouts` is what `@group(n)` indexes, so a
 * reordered list binds the wrong set to the wrong slot — a failure WebGPU
 * reports at the pipeline, a command away from the layout that was wrong.
 *
 * @param {object} state The replayer's mutable state.
 * @param {bigint} sequence
 * @param {{ layout: { index: number, generation: number },
 *           label: string | null,
 *           bindGroupLayouts: { index: number, generation: number }[],
 *           pushConstants: { stages: string[], offset: number,
 *                            size: number } | null }} command
 */
export function createPipelineLayout(state, sequence, command) {
  const named = `pipeline layout ${command.layout.index}.${command.layout.generation} (command ${sequence})`;
  if (!state.device) {
    state.errors.push(`${named} was created before any device opened`);
    return;
  }
  if (command.pushConstants !== null) {
    const stages =
      command.pushConstants.stages
        .map((stage) => `ShaderStages::${stage}`)
        .join(' | ') || '(no stages)';
    state.errors.push(
      `${named} sets a push-constant range (${stages}, offset ${command.pushConstants.offset}, ` +
        `size ${command.pushConstants.size}), and WebGPU has no push constants at all: WGSL ` +
        'cannot express one, so Features::PUSH_CONSTANTS is never reported and a ' +
        'GPUPipelineLayoutDescriptor has no member to carry the range'
    );
    return;
  }
  const bindGroupLayouts = [];
  for (const [at, handle] of command.bindGroupLayouts.entries()) {
    const bindGroupLayout = state.bindGroupLayouts.get(handle);
    if (bindGroupLayout === undefined) {
      state.errors.push(
        `${named} names bind group layout ${handle.index}.${handle.generation} at set ${at}, ` +
          'which this replayer holds no live bind group layout under'
      );
      return;
    }
    bindGroupLayouts.push(bindGroupLayout);
  }
  let made;
  try {
    made = state.device.createPipelineLayout({
      // No label rather than an empty one, as `createBuffer` passes it.
      ...(command.label === null ? {} : { label: command.label }),
      bindGroupLayouts,
    });
  } catch (error) {
    state.errors.push(`${named} could not be created: ${String(error)}`);
    return;
  }
  state.pipelineLayouts.insert(command.layout, made);
}

/**
 * Lets go of a pipeline layout.
 *
 * **LETTING GO IS THE WHOLE OF THE RELEASE**, as it is for a sampler, a view, a
 * bind-group layout and a bind group: a `GPUPipelineLayout` has no `destroy()`
 * — it is a description of a resource interface rather than an allocation — so
 * there is nothing to call.
 *
 * A destroy naming nothing live is a no-op in both of its ways, and — like the
 * bind-group layout's — that is the **ordinary** path rather than an edge one:
 * every layout {@link createPipelineLayout} refuses above (a `Some` range, an
 * unresolvable set) leaves its handle empty, and the caller that pre-allocated
 * the handle destroys it all the same.
 *
 * @param {object} state The replayer's mutable state.
 * @param {{ layout: { index: number, generation: number } }} command
 */
export function destroyPipelineLayout(state, command) {
  state.pipelineLayouts.remove(command.layout);
}

/**
 * Creates a compute pipeline on the open device and files it under the handle
 * wasm allocated.
 *
 * `createBuffer`'s shape — synchronous, no reply, every failure into
 * `Replayer#takeError` — and **the first creation that resolves handles
 * into two *different* non-buffer tables**: `layout` against
 * `state.pipelineLayouts` and `module` against `state.shaderModules`. A handle
 * carries no kind, so the two could hold identical bits; the field each arrived
 * in is what says which table it indexes. Three things are decided here.
 *
 *   * **Either handle resolving to nothing goes to the error queue naming which
 *     one** — the layout or the module — never a throw. This is
 *     `createPipelineLayout`'s set-resolution judgement with a sharper edge:
 *     there are *two* tables, so the two failures must read distinctly, or a
 *     stale layout and a stale module would be indistinguishable in the log. A
 *     pipeline naming a stale resource is a far side that got its ordering wrong
 *     mid-frame, and taking the frame down would abandon every command after it.
 *   * **`workgroupSize` is carried on the wire and DROPPED here, and that is NOT
 *     a refusal.** WebGPU — like Vulkan — reads the workgroup size from the
 *     shader's `@workgroup_size(x, y, z)` attribute, not from the descriptor:
 *     `GPUComputePipelineDescriptor` has no member for it, and only Metal reads
 *     it from the descriptor, which is why `crcbl_hal::ComputePipelineDesc`
 *     carries it at all. So this does not pass it and does not refuse it — the
 *     authoritative copy is in the WGSL the module already carries, and the
 *     descriptor's copy is a cross-check for backends that cannot see the
 *     shader's. Dropping it changes nothing, unlike dropping a push-constant
 *     range, which would lose data — which is why `createPipelineLayout` refuses
 *     a `Some` range and this passes `workgroupSize` by in silence.
 *   * **`createComputePipeline` errors are async, exactly like
 *     `createShaderModule`.** A bad entry point, or a shader/layout mismatch,
 *     returns a `GPUComputePipeline` object and reports the error through
 *     `uncapturederror` a task later — `createComputePipelineAsync` is the
 *     alternative and is deliberately not used, because it would mean deferring
 *     this creation to a promise, the machinery the whole buffer/image/pipeline
 *     family does without. So this builds synchronously and lets the failure
 *     surface through the device's `uncapturederror` listener
 *     (`requestDevice`) into the same queue a `createBuffer` throw feeds.
 *
 * @param {object} state The replayer's mutable state.
 * @param {bigint} sequence
 * @param {{ pipeline: { index: number, generation: number },
 *           label: string | null,
 *           layout: { index: number, generation: number },
 *           module: { index: number, generation: number },
 *           entryPoint: string, workgroupSize: number[] }} command
 */
export function createComputePipeline(state, sequence, command) {
  const named = `compute pipeline ${command.pipeline.index}.${command.pipeline.generation} (command ${sequence})`;
  if (!state.device) {
    state.errors.push(`${named} was created before any device opened`);
    return;
  }
  const layout = state.pipelineLayouts.get(command.layout);
  if (layout === undefined) {
    state.errors.push(
      `${named} names pipeline layout ${command.layout.index}.${command.layout.generation} as its layout, ` +
        'which this replayer holds no live pipeline layout under'
    );
    return;
  }
  const module = state.shaderModules.get(command.module);
  if (module === undefined) {
    state.errors.push(
      `${named} names shader module ${command.module.index}.${command.module.generation} as its compute stage, ` +
        'which this replayer holds no live shader module under'
    );
    return;
  }
  let pipeline;
  try {
    // `command.workgroupSize` is deliberately not passed: WebGPU reads it from
    // the module's `@workgroup_size`, and `GPUComputePipelineDescriptor` has no
    // member for it. See the function docs.
    pipeline = state.device.createComputePipeline({
      // No label rather than an empty one, as `createBuffer` passes it.
      ...(command.label === null ? {} : { label: command.label }),
      layout,
      compute: { module, entryPoint: command.entryPoint },
    });
  } catch (error) {
    state.errors.push(`${named} could not be created: ${String(error)}`);
    return;
  }
  state.computePipelines.insert(command.pipeline, pipeline);
}

/**
 * Lets go of a compute pipeline.
 *
 * **LETTING GO IS THE WHOLE OF THE RELEASE**, as it is for a shader module and a
 * pipeline layout: a `GPUComputePipeline` has no `destroy()` — it holds no
 * allocation this side can free — so there is nothing to call.
 *
 * A destroy naming nothing live is a no-op in both of its ways — a stale
 * generation and an empty slot — exactly as every other destroy here, because
 * `HandleTable#remove` answers `undefined` for both. Like the
 * pipeline-layout's, the empty slot is the *ordinary* case: every pipeline
 * {@link createComputePipeline} refuses above (an unresolvable layout or module)
 * leaves its handle empty, and the caller that pre-allocated it destroys it all
 * the same.
 *
 * @param {object} state The replayer's mutable state.
 * @param {{ pipeline: { index: number, generation: number } }} command
 */
export function destroyComputePipeline(state, command) {
  state.computePipelines.remove(command.pipeline);
}

/**
 * Creates a render pipeline on the open device and files it under the handle
 * wasm allocated.
 *
 * **The largest descriptor on the seam**, and the one whose imperfect mappings
 * are the substance of this family. `createComputePipeline`'s shape once more —
 * synchronous, no reply, every failure into `Replayer#takeError` — with
 * *three* handles resolved and several fields WebGPU cannot take as the seam
 * spells them.
 *
 *   * **Three handles, three distinct misses.** `layout` resolves against
 *     `state.pipelineLayouts`; `vertexModule` and — when the fragment is
 *     present — the fragment module against `state.shaderModules`. A handle
 *     carries no kind, so a miss names *which* — the layout, the vertex module,
 *     or the fragment module — never a throw, for `createImageView`'s reason: a
 *     stale handle is a far side that got its ordering wrong mid-frame.
 *   * **`vertex.buffers` is always `[]`.** The engine pulls geometry from
 *     storage buffers — there is no vertex-buffer layout on this seam — so there
 *     is nothing to describe and the empty array is the faithful translation.
 *   * **`fragment: null` omits the whole `GPUFragmentState`** — a depth-only
 *     pass (a shadow map, a prepass) — rather than passing an empty one.
 *   * **`PolygonMode::Line` is refused.** Wireframe is `Features::POLYGON_MODE_LINE`,
 *     native-only, and WebGPU has no core expression for it: there is no
 *     `GPUPrimitiveState` member and a fill mode is the only one. `Fill`
 *     proceeds; `Line` is refused by name, as `createPipelineLayout` refuses a
 *     push-constant range.
 *   * **`depth_clamp` is `primitive.unclippedDepth`, feature-gated.** `true`
 *     needs `depth-clip-control`; a device that did not enable it refuses `true`,
 *     the way {@link webgpuTextureFormatFor} refuses a gated format against the
 *     device's own features. `false` proceeds and sets nothing.
 *   * **There is no stencil `reference` to drop.** WebGPU has no
 *     `stencilReference` in the pipeline — it is per-pass state — and neither
 *     does the seam, so nothing on the wire carries one and
 *     `Replayer#setStencilReference` is the only thing that decides what
 *     a draw compares against. Binding a pipeline must therefore leave the
 *     pass's current reference alone, which on WebGPU it cannot help doing.
 *   * **`DepthBias.constant` needs no check.** It is an `i32` on the seam for
 *     the reason `GPUDepthBias` is one — both count the depth buffer's minimum
 *     resolvable difference in whole units — so the decoded word is already in
 *     range and already an integer, and there is nothing for WebIDL's
 *     `[EnforceRange] long` conversion to throw on. `depthBiasSlopeScale` and
 *     `depthBiasClamp` are floats and map directly.
 *   * **`samples` must be 1 or 4.** WebGPU allows no other `count`; any other is
 *     refused by name.
 *   * **Each format goes through {@link webgpuTextureFormatFor}** — the
 *     depth-stencil's and every colour target's — so a device-gated or unknown
 *     format is refused here, at the command that asked, exactly as `createImage`
 *     does. An empty `targets` list with a fragment stage is a real
 *     writes-nothing pass and proceeds.
 *   * **`createRenderPipeline` errors are async**, exactly as
 *     `createComputePipeline` and `createShaderModule`: built synchronously,
 *     not awaited, a bad pipeline surfacing through the device's
 *     `uncapturederror` listener rather than through `createRenderPipelineAsync`,
 *     the machinery this family does without.
 *
 * @param {object} state The replayer's mutable state.
 * @param {bigint} sequence
 * @param {{ pipeline: { index: number, generation: number },
 *           label: string | null,
 *           layout: { index: number, generation: number },
 *           vertexModule: { index: number, generation: number },
 *           vertexEntryPoint: string,
 *           fragment: { module: { index: number, generation: number },
 *                       entryPoint: string } | null,
 *           primitive: object, depthStencil: object | null,
 *           multisample: object, colorTargets: object[] }} command
 */
export function createGraphicsPipeline(state, sequence, command) {
  const named = `graphics pipeline ${command.pipeline.index}.${command.pipeline.generation} (command ${sequence})`;
  if (!state.device) {
    state.errors.push(`${named} was created before any device opened`);
    return;
  }
  const layout = state.pipelineLayouts.get(command.layout);
  if (layout === undefined) {
    state.errors.push(
      `${named} names pipeline layout ${command.layout.index}.${command.layout.generation} as its layout, ` +
        'which this replayer holds no live pipeline layout under'
    );
    return;
  }
  const vertexModule = state.shaderModules.get(command.vertexModule);
  if (vertexModule === undefined) {
    state.errors.push(
      `${named} names shader module ${command.vertexModule.index}.${command.vertexModule.generation} as its vertex stage, ` +
        'which this replayer holds no live shader module under'
    );
    return;
  }
  let fragmentModule;
  if (command.fragment !== null) {
    fragmentModule = state.shaderModules.get(command.fragment.module);
    if (fragmentModule === undefined) {
      state.errors.push(
        `${named} names shader module ${command.fragment.module.index}.${command.fragment.module.generation} as its fragment stage, ` +
          'which this replayer holds no live shader module under'
      );
      return;
    }
  }

  // PolygonMode::Line has no core WebGPU expression — wireframe is native-only.
  if (command.primitive.polygonMode === 'Line') {
    state.errors.push(
      `${named} asks for PolygonMode::Line, and WebGPU has no wireframe fill mode: ` +
        'a line polygon mode is Features::POLYGON_MODE_LINE, which is native-only, ' +
        'and a GPUPrimitiveState has no member for it'
    );
    return;
  }
  // depth_clamp maps to primitive.unclippedDepth, which is feature-gated.
  let unclippedDepth = false;
  if (command.primitive.depthClamp) {
    if (!state.device.features?.has('depth-clip-control')) {
      state.errors.push(
        `${named} sets depth_clamp, which WebGPU spells primitive.unclippedDepth and gates ` +
          'behind the depth-clip-control feature this device did not enable'
      );
      return;
    }
    unclippedDepth = true;
  }
  const primitive = {
    topology: PRIMITIVE_TOPOLOGY[command.primitive.topology],
    frontFace: FRONT_FACE[command.primitive.frontFace],
    cullMode: CULL_MODE[command.primitive.cullMode],
    ...(unclippedDepth ? { unclippedDepth: true } : {}),
  };

  let depthStencil;
  if (command.depthStencil !== null) {
    const ds = command.depthStencil;
    const format = webgpuTextureFormatFor(ds.format, state.device.features);
    if (format.reason !== null) {
      state.errors.push(`${named} depth-stencil ${format.reason}`);
      return;
    }
    depthStencil = {
      format: format.name,
      depthWriteEnabled: ds.depthWrite,
      depthCompare: SAMPLER_COMPARE_FUNCTION[ds.depthCompare],
      // No range or integrality check: the seam's constant is an `i32` and
      // `readDepthStencilState` decodes a signed word, so `[EnforceRange]`
      // has nothing left to throw on. See the function docs above.
      depthBias: ds.bias.constant,
      depthBiasSlopeScale: ds.bias.slopeScale,
      depthBiasClamp: ds.bias.clamp,
    };
    if (ds.stencil !== null) {
      // One GPUStencilFaceState per facing. There is no `reference` to set:
      // it is not a pipeline field in WebGPU and not one on the seam either —
      // setStencilReference on the open pass is the only channel.
      const faceToGpu = (face) => ({
        compare: SAMPLER_COMPARE_FUNCTION[face.compare],
        failOp: STENCIL_OPERATION[face.failOp],
        depthFailOp: STENCIL_OPERATION[face.depthFailOp],
        passOp: STENCIL_OPERATION[face.passOp],
      });
      depthStencil.stencilFront = faceToGpu(ds.stencil.front);
      depthStencil.stencilBack = faceToGpu(ds.stencil.back);
      depthStencil.stencilReadMask = ds.stencil.readMask;
      depthStencil.stencilWriteMask = ds.stencil.writeMask;
    }
  }

  const samples = command.multisample.samples;
  if (samples !== 1 && samples !== 4) {
    state.errors.push(
      `${named} asks for ${samples} samples, and WebGPU's multisample count must be 1 or 4`
    );
    return;
  }
  const multisample = {
    count: samples,
    // Every sample covered. The seam carries no mask — Metal's pipeline
    // descriptor has no member for one — so the value is stated here rather
    // than decoded, and `GPUMultisampleState.mask` defaults to this anyway.
    mask: 0xffffffff,
    alphaToCoverageEnabled: command.multisample.alphaToCoverage,
  };

  const targets = [];
  for (const [at, target] of command.colorTargets.entries()) {
    const format = webgpuTextureFormatFor(target.format, state.device.features);
    if (format.reason !== null) {
      state.errors.push(`${named} colour target ${at} ${format.reason}`);
      return;
    }
    let writeMask = 0;
    for (const channel of target.writeMask)
      writeMask |= COLOR_WRITE_BIT[channel];
    const entry = { format: format.name, writeMask };
    if (target.blend !== null) {
      entry.blend = {
        color: {
          srcFactor: BLEND_FACTOR[target.blend.colorSrc],
          dstFactor: BLEND_FACTOR[target.blend.colorDst],
          operation: BLEND_OPERATION[target.blend.colorOp],
        },
        alpha: {
          srcFactor: BLEND_FACTOR[target.blend.alphaSrc],
          dstFactor: BLEND_FACTOR[target.blend.alphaDst],
          operation: BLEND_OPERATION[target.blend.alphaOp],
        },
      };
    }
    targets.push(entry);
  }

  let pipeline;
  try {
    pipeline = state.device.createRenderPipeline({
      // No label rather than an empty one, as `createBuffer` passes it.
      ...(command.label === null ? {} : { label: command.label }),
      layout,
      // Empty buffers, always: vertex pulling is the only geometry path, so
      // there is no vertex-buffer layout to describe. See the function docs.
      vertex: {
        module: vertexModule,
        entryPoint: command.vertexEntryPoint,
        buffers: [],
      },
      primitive,
      ...(depthStencil === undefined ? {} : { depthStencil }),
      multisample,
      // Omit the fragment member entirely for a depth-only pass.
      ...(command.fragment === null
        ? {}
        : {
            fragment: {
              module: fragmentModule,
              entryPoint: command.fragment.entryPoint,
              targets,
            },
          }),
    });
  } catch (error) {
    state.errors.push(`${named} could not be created: ${String(error)}`);
    return;
  }
  state.graphicsPipelines.insert(command.pipeline, pipeline);
}

/**
 * Lets go of a graphics pipeline.
 *
 * **LETTING GO IS THE WHOLE OF THE RELEASE**, as it is for a compute pipeline: a
 * `GPURenderPipeline` has no `destroy()` — it holds no allocation this side can
 * free — so there is nothing to call.
 *
 * A destroy naming nothing live is a no-op in both of its ways — a stale
 * generation and an empty slot — and, like the compute-pipeline's, the empty
 * slot is the *ordinary* case: every pipeline {@link createGraphicsPipeline}
 * refuses above (a `Line` polygon mode, an unresolvable layout or module, a
 * forbidden `samples` count) leaves its handle empty, and the caller that
 * pre-allocated it destroys it all the same.
 *
 * @param {object} state The replayer's mutable state.
 * @param {{ pipeline: { index: number, generation: number } }} command
 */
export function destroyGraphicsPipeline(state, command) {
  state.graphicsPipelines.remove(command.pipeline);
}
