// Command-encoder lifecycle, debug labels/markers, pipeline barrier, render
// pass, and compute pass handlers for `Replayer`.

import { LOAD_OP, STORE_OP } from './pipeline-state.js';

/**
 * Opens the implicit-current command encoder.
 *
 * **No handle to file it under**, unlike every resource creation: the encoder
 * is the one `crcbl-hal`'s recording methods record into without naming it,
 * so it is held in `state.currentEncoder` rather than a table.
 * {@link finish} is what turns it into a command buffer at a handle.
 *
 * `queue` is DROPPED, and that is not a refusal. WebGPU has one implicit queue,
 * `device.queue`, so there is no queue for a handle to select — the field
 * crosses so a transposition is visible and is ignored here, exactly as a
 * compute pipeline's `workgroupSize` is.
 *
 * @param {object} state The replayer's mutable state.
 * @param {bigint} sequence
 * @param {{ label: string | null, queue: { index: number, generation: number } }} command
 */
export function createCommandEncoder(state, sequence, command) {
  if (!state.device) {
    state.errors.push(
      `command encoder (command ${sequence}) was created before any device opened`
    );
    return;
  }
  state.currentEncoder = state.device.createCommandEncoder(
    command.label === null ? {} : { label: command.label }
  );
  state.currentPass = null;
  state.currentComputePass = null;
  state.debugGroups.length = 0;
}

// WHY THE THREE DEBUG COMMANDS GET NO PROBE GROUP, and probably never will.
//
// `web/tools/probe-groups.mjs` gates this replayer command by command against
// a real `GPUDevice`, and every group there works the same way: encode a
// frame, read something back, and hold the bytes against a value only the
// command under test could have produced. `BeginDebugLabel`, `EndDebugLabel`
// and `InsertDebugMarker` cannot be gated that way, because WebGPU gives a
// page no way to observe them at all. `pushDebugGroup`, `popDebugGroup` and
// `insertDebugMarker` return nothing, change no resource, and are readable
// only inside a native capture tool attached to the browser process — there
// is no query, no error and no pixel that differs between a frame that
// recorded them and one that did not.
//
// So a group here would encode the three calls and then assert the frame
// still submitted, which is the shape this repository keeps deleting: a check
// that passes identically whether the commands were replayed or dropped on
// the floor. What IS checkable is which scope each call lands on and what the
// malformed cases do, and that is already covered without a browser:
// `web/tools/gpu-replay.mjs` replays all three against a stub device whose
// encoder and pass objects record their own `pushDebugGroup`,
// `popDebugGroup` and `insertDebugMarker` calls, so a push that went to the
// wrong object — the unbalanced group that would cost a real `finish()` — and
// every error-queue arm below fail there by name.
//
// If that changes — a WebGPU extension that reports recorded markers back, or
// a headless capture the harness can read — a group belongs here and this
// comment is what should be deleted.

/**
 * The scope a debug op records onto: the innermost open one.
 *
 * `pushDebugGroup`, `popDebugGroup` and `insertDebugMarker` exist on
 * `GPUCommandEncoder`, `GPURenderPassEncoder` and `GPUComputePassEncoder`
 * alike, so a marker belongs to whichever of the three the stream is inside —
 * `state.currentPass` if a render pass is open, else
 * `state.currentComputePass`, else the encoder itself. `null` means there is
 * no encoder either, which every caller turns into an error-queue line.
 *
 * The pass encoders are checked FIRST because a pass is open *on* the encoder:
 * recording a group on the encoder while a pass is open is what WebGPU
 * forbids, and it costs the whole `finish()`.
 *
 * @param {object} state The replayer's mutable state.
 * @returns {GPUCommandEncoder | GPURenderPassEncoder | GPUComputePassEncoder | null}
 */
function debugScope(state) {
  return state.currentPass ?? state.currentComputePass ?? state.currentEncoder;
}

/**
 * Opens a labelled region on the innermost open scope — `BeginDebugLabel` →
 * `pushDebugGroup(label)`.
 *
 * THE SCOPE IS REMEMBERED, not re-derived at pop time: see
 * `state.debugGroups` for why that is the difference between a balanced
 * frame and a refused `finish()`.
 *
 * A REGION WITH NO ENCODER OPEN GOES TO THE ERROR QUEUE and does not throw —
 * the mid-frame ordering fault every recording arm refuses.
 *
 * @param {object} state The replayer's mutable state.
 * @param {bigint} sequence
 * @param {{ label: string }} command
 */
export function beginDebugLabel(state, sequence, command) {
  const scope = debugScope(state);
  if (!scope) {
    state.errors.push(
      `a debug label was begun (command ${sequence}) with no command encoder open`
    );
    return;
  }
  scope.pushDebugGroup(command.label);
  state.debugGroups.push(scope);
}

/**
 * Closes the innermost open region — `EndDebugLabel` → `popDebugGroup()` on
 * the scope that pushed it.
 *
 * POPPING WITH NO REGION OPEN IS A MALFORMED STREAM, routed to the error queue
 * rather than thrown — {@link endRenderPass}'s judgement, and the
 * same reasoning: an unbalanced label is the far side's bug, and throwing
 * would abandon every command after it in the frame.
 *
 * @param {object} state The replayer's mutable state.
 * @param {bigint} sequence
 */
export function endDebugLabel(state, sequence) {
  const scope = state.debugGroups.pop();
  if (scope === undefined) {
    state.errors.push(
      `a debug label was ended (command ${sequence}) with none open`
    );
    return;
  }
  scope.popDebugGroup();
}

/**
 * Marks a point in time on the innermost open scope — `InsertDebugMarker` →
 * `insertDebugMarker(label)`.
 *
 * IT OPENS NO REGION, which is why it is a command of its own rather than a
 * flag on {@link beginDebugLabel}: nothing is pushed, so
 * `state.debugGroups` is untouched and a later `EndDebugLabel` does not see
 * it. A marker with no encoder open goes to the error queue.
 *
 * @param {object} state The replayer's mutable state.
 * @param {bigint} sequence
 * @param {{ label: string }} command
 */
export function insertDebugMarker(state, sequence, command) {
  const scope = debugScope(state);
  if (!scope) {
    state.errors.push(
      `a debug marker was inserted (command ${sequence}) with no command encoder open`
    );
    return;
  }
  scope.insertDebugMarker(command.label);
}

/**
 * Opens a render pass on the implicit-current encoder.
 *
 * This slice records a pass with a `LoadOp::Clear` colour attachment and no
 * draws — the clear is the whole of it — so what matters here is that every
 * attachment's view resolves and the load/store ops lower correctly. Draws,
 * bindings and pipelines are a later slice and have no arm yet.
 *
 * A PASS WITH NO ENCODER, OR AN UNRESOLVABLE VIEW, GOES TO THE ERROR QUEUE and
 * does not throw — both are a far side that got its ordering wrong mid-frame,
 * which is `Replayer#takeError`'s case, not a reason to abandon the rest
 * of the frame. `state.currentPass` is left `null` so a later `EndRenderPass` is
 * itself a named malformed-stream error rather than a throw.
 *
 * @param {object} state The replayer's mutable state.
 * @param {bigint} sequence
 * @param {object} command
 */
export function beginRenderPass(state, sequence, command) {
  const named = `render pass (command ${sequence})`;
  if (!state.currentEncoder) {
    state.errors.push(`${named} was begun with no command encoder open`);
    return;
  }
  const colorAttachments = [];
  for (let i = 0; i < command.colorAttachments.length; i += 1) {
    const attachment = command.colorAttachments[i];
    const view = state.imageViews.get(attachment.view);
    if (view === undefined) {
      state.errors.push(
        `${named} colour attachment ${i} names image view ` +
          `${attachment.view.index}.${attachment.view.generation}, which this ` +
          'replayer holds no live view under'
      );
      return;
    }
    const entry = {
      view,
      loadOp: LOAD_OP[attachment.load],
      storeOp: STORE_OP[attachment.store],
      clearValue: attachment.clear.color,
    };
    if (attachment.resolve !== null) {
      const resolveTarget = state.imageViews.get(attachment.resolve);
      if (resolveTarget === undefined) {
        state.errors.push(
          `${named} colour attachment ${i} resolves into image view ` +
            `${attachment.resolve.index}.${attachment.resolve.generation}, which this ` +
            'replayer holds no live view under'
        );
        return;
      }
      entry.resolveTarget = resolveTarget;
    }
    colorAttachments.push(entry);
  }

  const descriptor = { colorAttachments };
  if (command.label !== null) descriptor.label = command.label;
  const ds = command.depthStencilAttachment;
  if (ds !== null) {
    const view = state.imageViews.get(ds.view);
    if (view === undefined) {
      state.errors.push(
        `${named} depth-stencil attachment names image view ` +
          `${ds.view.index}.${ds.view.generation}, which this replayer holds no live view under`
      );
      return;
    }
    // **EACH PLANE IS DESCRIBED ONLY IF THE ATTACHMENT HAS IT.** See
    // `attachmentPlanesFor` (`format.js`): the seam carries four ops whatever
    // the format, and WebGPU refuses the whole `finish()` — every command in
    // the frame, not just this pass — if ops are set for a plane the
    // attachment does not have. A `depth32float` shadow atlas is the case that
    // costs a frame: it has no stencil plane, so `stencilLoadOp` and
    // `stencilStoreOp` must be *absent* rather than any value.
    const planes = state.viewPlanes.get(view);
    if (planes === undefined) {
      state.errors.push(
        `${named} depth-stencil attachment names image view ` +
          `${ds.view.index}.${ds.view.generation}, which this replayer holds no ` +
          'plane record for'
      );
      return;
    }
    // `read_only` maps to both `depthReadOnly` and `stencilReadOnly`: the HAL
    // carries one flag because a read-only depth attachment is read-only in
    // both planes. WebGPU forbids load/store ops on a read-only plane too, so
    // a read-only attachment reaches the browser with none of the four — the
    // same absence as an absent plane, for the other reason.
    descriptor.depthStencilAttachment = {
      view,
      ...(planes.depth
        ? {
            depthReadOnly: ds.readOnly,
            ...(ds.readOnly
              ? {}
              : {
                  depthLoadOp: LOAD_OP[ds.depthLoad],
                  depthStoreOp: STORE_OP[ds.depthStore],
                  depthClearValue: ds.clear.depth,
                }),
          }
        : {}),
      ...(planes.stencil
        ? {
            stencilReadOnly: ds.readOnly,
            ...(ds.readOnly
              ? {}
              : {
                  stencilLoadOp: LOAD_OP[ds.stencilLoad],
                  stencilStoreOp: STORE_OP[ds.stencilStore],
                  stencilClearValue: ds.clear.stencil,
                }),
          }
        : {}),
    };
  }
  const timestampWrites = resolveTimestampWrites(
    state,
    named,
    command.timestampWrites
  );
  if (timestampWrites === undefined) return;
  if (timestampWrites !== null) descriptor.timestampWrites = timestampWrites;
  state.currentPass = state.currentEncoder.beginRenderPass(descriptor);
}

/**
 * Resolves a pass's `timestampWrites` into the GPU object WebGPU wants, or
 * `null` when the pass is untimed.
 *
 * Returns `undefined` for a pair this replayer refuses, having already put the
 * reason on the error queue — the caller must abandon the pass, because
 * beginning it without the writes would produce a pass that runs and measures
 * nothing, and a profiler would read the unwritten queries back as a frame
 * that took no time. That is the failure the seam moved timestamps into the
 * pass descriptor to prevent, so it must not be reintroduced here.
 *
 * The two indices must be distinct and inside the set — both are WebGPU's own
 * validation, refused by name here so the diagnosis is this command rather
 * than a device error attributed to nothing a frame later.
 *
 * @param {object} state The replayer's mutable state.
 * @param {string} named
 * @param {{ set: { index: number, generation: number },
 *           beginningOfPass: number, endOfPass: number } | null | undefined} writes
 * @returns {GPUComputePassTimestampWrites | null | undefined}
 */
function resolveTimestampWrites(state, named, writes) {
  if (!writes) return null;
  const entry = state.querySets.get(writes.set);
  if (entry === undefined) {
    state.errors.push(
      `${named} takes its timestamps in query set ` +
        `${writes.set.index}.${writes.set.generation}, which this replayer holds no live set under`
    );
    return undefined;
  }
  if (writes.beginningOfPass === writes.endOfPass) {
    state.errors.push(
      `${named} writes both of its timestamps into query ${writes.beginningOfPass}; WebGPU ` +
        'requires beginningOfPassWriteIndex and endOfPassWriteIndex to be distinct'
    );
    return undefined;
  }
  for (const index of [writes.beginningOfPass, writes.endOfPass]) {
    if (index >= entry.count) {
      state.errors.push(
        `${named} writes a timestamp into query ${index} of a ${entry.count}-query set`
      );
      return undefined;
    }
  }
  return {
    querySet: entry.set,
    beginningOfPassWriteIndex: writes.beginningOfPass,
    endOfPassWriteIndex: writes.endOfPass,
  };
}

/**
 * Closes the render pass on the implicit-current encoder.
 *
 * ENDING WITH NO OPEN PASS IS A MALFORMED STREAM, routed to the error queue
 * rather than thrown — a mis-nested pass is the far side's ordering bug, and
 * throwing would take down every command after it in the frame.
 *
 * @param {object} state The replayer's mutable state.
 * @param {bigint} sequence
 */
export function endRenderPass(state, sequence) {
  if (!state.currentPass) {
    state.errors.push(
      `a render pass was ended (command ${sequence}) with none open`
    );
    return;
  }
  state.currentPass.end();
  state.currentPass = null;
}

/**
 * Binds a graphics pipeline onto the open render pass.
 *
 * A BIND WITH NO PASS OPEN, OR AN UNRESOLVABLE PIPELINE, GOES TO THE ERROR
 * QUEUE and does not throw — both are a far side that got its ordering wrong
 * mid-frame, `Replayer#takeError`'s case, not a reason to abandon the
 * rest of the frame.
 *
 * @param {object} state The replayer's mutable state.
 * @param {bigint} sequence
 * @param {{ pipeline: { index: number, generation: number } }} command
 */
export function bindGraphicsPipeline(state, sequence, command) {
  if (!state.currentPass) {
    state.errors.push(
      `a graphics pipeline was bound (command ${sequence}) with no render pass open`
    );
    return;
  }
  const pipeline = state.graphicsPipelines.get(command.pipeline);
  if (pipeline === undefined) {
    state.errors.push(
      `a graphics pipeline was bound (command ${sequence}) naming pipeline ` +
        `${command.pipeline.index}.${command.pipeline.generation}, which this ` +
        'replayer holds no live graphics pipeline under'
    );
    return;
  }
  state.currentPass.setPipeline(pipeline);
}

/**
 * Binds a bind group to a slot on WHICHEVER pass is open — render or compute.
 *
 * A `BindGroup` is legal in both a render pass and a compute pass, and
 * `setBindGroup(slot, group, dynamicOffsets)` has the same shape on both
 * encoders, so this resolves the active pass: `state.currentPass` if a render
 * pass is open, else `state.currentComputePass` if a compute pass is, else the
 * error queue.
 *
 * A BIND WITH NO PASS OPEN, OR AN UNRESOLVABLE GROUP, GOES TO THE ERROR QUEUE
 * and does not throw — the same mid-frame ordering fault
 * {@link bindGraphicsPipeline} refuses.
 *
 * `command.layout` is CARRIED AND NOT USED — WebGPU derives the binding layout
 * from the bound pipeline, so there is no descriptor member to hand it to. It
 * crosses so a transposition is visible and is dropped here, exactly as
 * {@link createCommandEncoder}'s `queue` is.
 *
 * @param {object} state The replayer's mutable state.
 * @param {bigint} sequence
 * @param {{ slot: number, group: { index: number, generation: number },
 *           dynamicOffsets: number[],
 *           layout: { index: number, generation: number } }} command
 */
export function bindGroup(state, sequence, command) {
  const pass = state.currentPass ?? state.currentComputePass;
  if (!pass) {
    state.errors.push(
      `a bind group was bound (command ${sequence}) with no render or compute pass open`
    );
    return;
  }
  const group = state.bindGroups.get(command.group);
  if (group === undefined) {
    state.errors.push(
      `a bind group was bound (command ${sequence}) naming bind group ` +
        `${command.group.index}.${command.group.generation}, which this ` +
        'replayer holds no live bind group under'
    );
    return;
  }
  pass.setBindGroup(command.slot, group, command.dynamicOffsets);
}

/**
 * Refuses a push-constant write, by name.
 *
 * WebGPU HAS NO PUSH CONSTANTS AT ALL, so this arm routes UNCONDITIONALLY to
 * the error queue, mirroring the refusal `createPipelineLayout`
 * (`pipelines.js`) already makes of a push-constant range.
 *
 * A push-constant range never survives `createPipelineLayout` — it is refused
 * there — so a valid stream cannot reach this arm inside a pass. The arm
 * exists so a hand-written encoder that emits a `PushConstants` is refused by
 * name rather than throwing off the dispatch's `default`.
 *
 * @param {object} state The replayer's mutable state.
 * @param {bigint} sequence
 * @param {{ stages: string[], offset: number,
 *           layout: { index: number, generation: number } }} command
 */
export function pushConstants(state, sequence, command) {
  const stages =
    command.stages.map((stage) => `ShaderStages::${stage}`).join(' | ') ||
    '(no stages)';
  state.errors.push(
    `a push constant was written (command ${sequence}) (${stages}, offset ` +
      `${command.offset}), and WebGPU has no push constants at all: WGSL ` +
      'cannot express one, so Features::PUSH_CONSTANTS is never reported and a ' +
      'GPUPipelineLayoutDescriptor has no member to carry the range'
  );
}

/**
 * Records a draw on the open render pass.
 *
 * A DRAW WITH NO PASS OPEN GOES TO THE ERROR QUEUE and does not throw — the
 * same mid-frame ordering fault the binds above refuse.
 *
 * `vertices` and `instances` are `{ start, end }` half-open ranges — the HAL's
 * `Range<u32>` — so the counts are their spans and the firsts are their starts.
 *
 * @param {object} state The replayer's mutable state.
 * @param {bigint} sequence
 * @param {{ vertices: { start: number, end: number },
 *           instances: { start: number, end: number } }} command
 */
export function draw(state, sequence, command) {
  if (!state.currentPass) {
    state.errors.push(
      `a draw was recorded (command ${sequence}) with no render pass open`
    );
    return;
  }
  const { vertices, instances } = command;
  state.currentPass.draw(
    vertices.end - vertices.start,
    instances.end - instances.start,
    vertices.start,
    instances.start
  );
}

/**
 * Binds the index buffer for subsequent indexed draws on the open render pass —
 * `BindIndexBuffer` → `setIndexBuffer(buffer, format, offset)`.
 *
 * ON THE PASS, for {@link draw}'s reason: `setIndexBuffer` is a
 * `GPURenderPassEncoder` method. The decoded `'Uint16'`/`'Uint32'` — the HAL
 * enum's own spelling — becomes WebGPU's `'uint16'`/`'uint32'`, and the `u64`
 * offset is narrowed with `Number`. With no pass open, or an unresolvable
 * buffer, the reason goes to the error queue rather than throwing.
 *
 * @param {object} state The replayer's mutable state.
 * @param {bigint} sequence
 * @param {{ buffer: { index: number, generation: number }, offset: bigint,
 *   format: string }} command
 */
export function bindIndexBuffer(state, sequence, command) {
  const named = `index buffer bind (command ${sequence})`;
  if (!state.currentPass) {
    state.errors.push(`${named} was recorded with no render pass open`);
    return;
  }
  const buffer = state.buffers.get(command.buffer);
  if (buffer === undefined) {
    state.errors.push(
      `${named} binds buffer ${command.buffer.index}.${command.buffer.generation}, ` +
        'which this replayer holds no live buffer under'
    );
    return;
  }
  const format = command.format === 'Uint16' ? 'uint16' : 'uint32';
  state.currentPass.setIndexBuffer(buffer, format, Number(command.offset));
}

/**
 * Records an indexed draw on the open render pass — `DrawIndexed` →
 * `drawIndexed(indexCount, instanceCount, firstIndex, baseVertex,
 * firstInstance)`.
 *
 * The two ranges become spans-and-firsts exactly as {@link draw} does,
 * with the signed `baseVertex` passed through between them. ON THE PASS, and a
 * draw with none open goes to the error queue.
 *
 * @param {object} state The replayer's mutable state.
 * @param {bigint} sequence
 * @param {{ indices: { start: number, end: number }, baseVertex: number,
 *   instances: { start: number, end: number } }} command
 */
export function drawIndexed(state, sequence, command) {
  if (!state.currentPass) {
    state.errors.push(
      `an indexed draw was recorded (command ${sequence}) with no render pass open`
    );
    return;
  }
  const { indices, baseVertex, instances } = command;
  state.currentPass.drawIndexed(
    indices.end - indices.start,
    instances.end - instances.start,
    indices.start,
    baseVertex,
    instances.start
  );
}

/**
 * Records an indirect non-indexed draw on the open render pass — `DrawIndirect`
 * → one or more `drawIndirect(indirectBuffer, indirectOffset)`.
 *
 * UNROLLED, because WebGPU's `drawIndirect` is a SINGLE draw — multi-draw
 * indirect is not core WebGPU — so a HAL `drawCount` becomes that many calls,
 * the `i`th reading its argument structure at `offset + i * stride`.
 * `drawCount === 1` is the common case and one call. Each call reads
 * `[vertexCount, instanceCount, firstVertex, firstInstance]` from the buffer.
 *
 * ON THE PASS, for {@link draw}'s reason, and a draw with none open
 * goes to the error queue. An unresolvable argument buffer is named there too,
 * mirroring {@link bindIndexBuffer}, rather than throwing.
 *
 * @param {object} state The replayer's mutable state.
 * @param {bigint} sequence
 * @param {{ buffer: { index: number, generation: number }, offset: bigint,
 *   drawCount: number, stride: number }} command
 */
export function drawIndirect(state, sequence, command) {
  const named = `an indirect draw (command ${sequence})`;
  if (!state.currentPass) {
    state.errors.push(`${named} was recorded with no render pass open`);
    return;
  }
  const buffer = state.buffers.get(command.buffer);
  if (buffer === undefined) {
    state.errors.push(
      `${named} reads args from buffer ${command.buffer.index}.${command.buffer.generation}, ` +
        'which this replayer holds no live buffer under'
    );
    return;
  }
  const offset = Number(command.offset);
  for (let i = 0; i < command.drawCount; i += 1) {
    state.currentPass.drawIndirect(buffer, offset + i * command.stride);
  }
}

/**
 * Records an indirect indexed draw on the open render pass —
 * `DrawIndexedIndirect` → one or more `drawIndexedIndirect(indirectBuffer,
 * indirectOffset)`.
 *
 * {@link drawIndirect}'s indexed twin and unrolled for its reason; the
 * only difference is the argument structure each call reads: `[indexCount,
 * instanceCount, firstIndex, baseVertex, firstInstance]`. Needs a bound index
 * buffer, exactly as {@link drawIndexed} does.
 *
 * @param {object} state The replayer's mutable state.
 * @param {bigint} sequence
 * @param {{ buffer: { index: number, generation: number }, offset: bigint,
 *   drawCount: number, stride: number }} command
 */
export function drawIndexedIndirect(state, sequence, command) {
  const named = `an indexed indirect draw (command ${sequence})`;
  if (!state.currentPass) {
    state.errors.push(`${named} was recorded with no render pass open`);
    return;
  }
  const buffer = state.buffers.get(command.buffer);
  if (buffer === undefined) {
    state.errors.push(
      `${named} reads args from buffer ${command.buffer.index}.${command.buffer.generation}, ` +
        'which this replayer holds no live buffer under'
    );
    return;
  }
  const offset = Number(command.offset);
  for (let i = 0; i < command.drawCount; i += 1) {
    state.currentPass.drawIndexedIndirect(buffer, offset + i * command.stride);
  }
}

/**
 * Sets the viewport on the open render pass — `Viewport` → `setViewport(x, y,
 * width, height, minDepth, maxDepth)`.
 *
 * ON THE PASS, not the encoder: WebGPU's `setViewport` is a
 * `GPURenderPassEncoder` method, so this needs `state.currentPass`. With none
 * open the viewport belongs to nothing, which goes to the error queue rather
 * than throwing — {@link draw}'s judgement.
 *
 * @param {object} state The replayer's mutable state.
 * @param {bigint} sequence
 * @param {{ viewport: { x: number, y: number, width: number, height: number,
 *   depthMin: number, depthMax: number } }} command
 */
export function setViewport(state, sequence, command) {
  if (!state.currentPass) {
    state.errors.push(
      `a viewport was set (command ${sequence}) with no render pass open`
    );
    return;
  }
  const { x, y, width, height, depthMin, depthMax } = command.viewport;
  state.currentPass.setViewport(x, y, width, height, depthMin, depthMax);
}

/**
 * Sets the scissor rectangle on the open render pass — `Rect2d` →
 * `setScissorRect(x, y, width, height)`.
 *
 * ON THE PASS, for {@link setViewport}'s reason. The wire `x`/`y` are
 * signed; `setScissorRect` takes unsigned coordinates and the browser rejects a
 * scissor that runs outside the attachment, so a negative origin surfaces there
 * as a device error rather than being clamped here — the seam carries what the
 * caller gave. With no pass open it goes to the error queue.
 *
 * @param {object} state The replayer's mutable state.
 * @param {bigint} sequence
 * @param {{ rect: { x: number, y: number, width: number, height: number } }}
 *   command
 */
export function setScissor(state, sequence, command) {
  if (!state.currentPass) {
    state.errors.push(
      `a scissor was set (command ${sequence}) with no render pass open`
    );
    return;
  }
  const { x, y, width, height } = command.rect;
  state.currentPass.setScissorRect(x, y, width, height);
}

/**
 * Sets the stencil reference on the open render pass — the wire `u32` →
 * `setStencilReference(reference)`.
 *
 * ON THE PASS, for {@link setViewport}'s reason, and the value passes
 * straight through: `GPUStencilValue` is a `u32` too, so there is nothing to
 * narrow and nothing a negative could mean. What the pipeline's
 * `stencilReadMask` does not cover, the comparison does not see — which is the
 * pipeline's business, not this arm's. With no pass open it goes to the error
 * queue, {@link setScissor}'s judgement: a mid-frame ordering fault on
 * the far side, not a reason to abandon the rest of the frame.
 *
 * @param {object} state The replayer's mutable state.
 * @param {bigint} sequence
 * @param {{ reference: number }} command
 */
export function setStencilReference(state, sequence, command) {
  if (!state.currentPass) {
    state.errors.push(
      `a stencil reference was set (command ${sequence}) with no render pass open`
    );
    return;
  }
  state.currentPass.setStencilReference(command.reference);
}

/**
 * Opens a compute pass on the implicit-current encoder.
 *
 * `ComputePassDesc` is only a label — compute has no attachments — so the whole
 * of the descriptor is `{ label }`, and the label is omitted when absent so the
 * descriptor an unlabelled pass hands `beginComputePass` is empty.
 *
 * A PASS WITH NO ENCODER GOES TO THE ERROR QUEUE and does not throw — a far side
 * that got its ordering wrong mid-frame, `Replayer#takeError`'s case, not
 * a reason to abandon the rest of the frame. `state.currentComputePass` is left
 * `null` so a later `EndComputePass` is itself a named malformed-stream error.
 *
 * @param {object} state The replayer's mutable state.
 * @param {bigint} sequence
 * @param {{ label: string | null,
 *           timestampWrites?: { set: { index: number, generation: number },
 *                               beginningOfPass: number, endOfPass: number } | null }} command
 */
export function beginComputePass(state, sequence, command) {
  if (!state.currentEncoder) {
    state.errors.push(
      `compute pass (command ${sequence}) was begun with no command encoder open`
    );
    return;
  }
  const descriptor = command.label === null ? {} : { label: command.label };
  const timestampWrites = resolveTimestampWrites(
    state,
    `compute pass (command ${sequence})`,
    command.timestampWrites
  );
  if (timestampWrites === undefined) return;
  if (timestampWrites !== null) descriptor.timestampWrites = timestampWrites;
  state.currentComputePass = state.currentEncoder.beginComputePass(descriptor);
}

/**
 * Closes the compute pass on the implicit-current encoder.
 *
 * ENDING WITH NO OPEN PASS IS A MALFORMED STREAM, routed to the error queue
 * rather than thrown — {@link endRenderPass}'s judgement on the compute
 * pass.
 *
 * @param {object} state The replayer's mutable state.
 * @param {bigint} sequence
 */
export function endComputePass(state, sequence) {
  if (!state.currentComputePass) {
    state.errors.push(
      `a compute pass was ended (command ${sequence}) with none open`
    );
    return;
  }
  state.currentComputePass.end();
  state.currentComputePass = null;
}

/**
 * Binds a compute pipeline onto the open compute pass.
 *
 * A BIND WITH NO COMPUTE PASS OPEN, OR AN UNRESOLVABLE PIPELINE, GOES TO THE
 * ERROR QUEUE and does not throw — {@link bindGraphicsPipeline}'s
 * judgement on the compute pass and its pipeline table.
 *
 * @param {object} state The replayer's mutable state.
 * @param {bigint} sequence
 * @param {{ pipeline: { index: number, generation: number } }} command
 */
export function bindComputePipeline(state, sequence, command) {
  if (!state.currentComputePass) {
    state.errors.push(
      `a compute pipeline was bound (command ${sequence}) with no compute pass open`
    );
    return;
  }
  const pipeline = state.computePipelines.get(command.pipeline);
  if (pipeline === undefined) {
    state.errors.push(
      `a compute pipeline was bound (command ${sequence}) naming pipeline ` +
        `${command.pipeline.index}.${command.pipeline.generation}, which this ` +
        'replayer holds no live compute pipeline under'
    );
    return;
  }
  state.currentComputePass.setPipeline(pipeline);
}

/**
 * Records a dispatch on the open compute pass.
 *
 * A DISPATCH WITH NO COMPUTE PASS OPEN GOES TO THE ERROR QUEUE and does not
 * throw — the same mid-frame ordering fault the binds refuse. The three counts
 * are workgroup counts, handed straight to `dispatchWorkgroups`.
 *
 * @param {object} state The replayer's mutable state.
 * @param {bigint} sequence
 * @param {{ x: number, y: number, z: number }} command
 */
export function dispatch(state, sequence, command) {
  if (!state.currentComputePass) {
    state.errors.push(
      `a dispatch was recorded (command ${sequence}) with no compute pass open`
    );
    return;
  }
  state.currentComputePass.dispatchWorkgroups(command.x, command.y, command.z);
}

/**
 * Records an indirect dispatch on the open compute pass — `DispatchIndirect` →
 * `dispatchWorkgroupsIndirect(indirectBuffer, indirectOffset)`.
 *
 * NOT UNROLLED, unlike {@link drawIndirect}: WebGPU's indirect
 * dispatch is a single dispatch and so is the HAL call, so exactly one call is
 * made and the command carries no count and no stride. The argument structure
 * WebGPU reads is `[workgroupCountX, workgroupCountY, workgroupCountZ]`, and
 * the `u64` offset is narrowed with `Number` as every other buffer offset here
 * is.
 *
 * A DISPATCH WITH NO COMPUTE PASS OPEN, OR AN UNRESOLVABLE ARGUMENT BUFFER,
 * GOES TO THE ERROR QUEUE and does not throw — {@link dispatch}'s and
 * {@link drawIndirect}'s judgement.
 *
 * @param {object} state The replayer's mutable state.
 * @param {bigint} sequence
 * @param {{ buffer: { index: number, generation: number }, offset: bigint }}
 *   command
 */
export function dispatchIndirect(state, sequence, command) {
  const named = `an indirect dispatch (command ${sequence})`;
  if (!state.currentComputePass) {
    state.errors.push(`${named} was recorded with no compute pass open`);
    return;
  }
  const buffer = state.buffers.get(command.buffer);
  if (buffer === undefined) {
    state.errors.push(
      `${named} reads its workgroup counts from buffer ` +
        `${command.buffer.index}.${command.buffer.generation}, which this ` +
        'replayer holds no live buffer under'
    );
    return;
  }
  state.currentComputePass.dispatchWorkgroupsIndirect(
    buffer,
    Number(command.offset)
  );
}

/**
 * The documented no-op: a pipeline barrier records NOTHING on the encoder.
 *
 * THIS IS THE ONE ARM WHOSE CORRECTNESS IS "DOES NOTHING, ON PURPOSE." WebGPU
 * serialises its single implicit queue and inserts every hazard barrier itself
 * — the same reason a `Submit`'s `waits`/`signals` have no home (see
 * `submit` in `transfers.js`) — so there is no transition for this to record
 * and nothing for a `commandEncoder` to do with the barrier lists. wasm still
 * sends them for wire fidelity (the barrier is a faithful transposition of the
 * HAL call), and `decodeCommand` decodes them whole, but replay ends here.
 *
 * Unlike the copies and the fill, this does NOT route a missing encoder to the
 * error queue: a barrier with no encoder open is still nothing to do, so there
 * is no failure to report. It is recognised — reaching this function rather
 * than the dispatch `default` throw is the whole point — and it returns having
 * touched neither `state.currentEncoder` nor the device.
 *
 * @param {object} _state The replayer's mutable state.
 * @param {bigint} _sequence
 * @param {{ buffers: object[], images: object[], global: boolean }} _command
 */
export function pipelineBarrier(_state, _sequence, _command) {
  // Intentionally empty — see the doc comment above.
}

/**
 * Seals the implicit-current encoder into a command buffer at the handle wasm
 * allocated.
 *
 * A FINISH WITH NO ENCODER OPEN IS A MALFORMED STREAM, into the error queue.
 * On success `state.currentEncoder` is cleared, so a stray recording command
 * after it is a named error rather than a call on a finished encoder.
 *
 * @param {object} state The replayer's mutable state.
 * @param {bigint} sequence
 * @param {{ commandBuffer: { index: number, generation: number } }} command
 */
export function finish(state, sequence, command) {
  if (!state.currentEncoder) {
    state.errors.push(
      `an encoder was finished (command ${sequence}) with none open`
    );
    return;
  }
  let buffer;
  try {
    buffer = state.currentEncoder.finish();
  } catch (error) {
    state.errors.push(
      `the command buffer ${command.commandBuffer.index}.${command.commandBuffer.generation} ` +
        `(command ${sequence}) could not be finished: ${String(error)}`
    );
    state.currentEncoder = null;
    state.currentPass = null;
    state.currentComputePass = null;
    state.debugGroups.length = 0;
    return;
  }
  state.commandBuffers.insert(command.commandBuffer, buffer);
  state.currentEncoder = null;
  state.currentPass = null;
  state.currentComputePass = null;
  state.debugGroups.length = 0;
}

/**
 * Lets go of a finished command buffer.
 *
 * **Letting go is the whole of the release**: a `GPUCommandBuffer` has no
 * `destroy()`, so dropping the reference is everything there is to do, exactly
 * as it is for a pipeline or a view. A destroy naming nothing live is a no-op
 * in both of its ways.
 *
 * @param {object} state The replayer's mutable state.
 * @param {{ commandBuffer: { index: number, generation: number } }} command
 */
export function destroyCommandBuffer(state, command) {
  state.commandBuffers.remove(command.commandBuffer);
}
