// Bind-group-layout and bind-group creation and destruction handlers for
// `Replayer`.

import {
  BINDING_COUNT_DEVICE_MAX,
  BUFFER_BINDING_WHOLE,
  MAX_BUFFER_BINDING,
  webgpuBindingLayoutFor,
  webgpuShaderStageFor,
} from './binding.js';

/**
 * Creates a bind-group layout on the open device and files it under the handle
 * wasm allocated.
 *
 * `createSampler`'s shape once more — synchronous, no reply, every failure
 * into `Replayer#takeError` — and the first creation whose body is a
 * **list**. Three things about that are decisions rather than mechanics.
 *
 * **THE WHOLE LAYOUT IS REFUSED, NEVER AN ENTRY DROPPED.** A layout missing one
 * of its bindings is not a smaller layout, it is a different one: the shader
 * compiled against the full set declares a binding the pipeline layout says
 * does not exist, and WebGPU refuses that at the *pipeline*, a command away
 * from the layout that was wrong. So the loop below returns on the first entry
 * it cannot express, leaving the slot empty and exactly one error naming the
 * binding.
 *
 * **`count` IS THE ONE THAT MUST NOT BE SMOOTHED OVER.** WebGPU core has no
 * binding arrays at all — `GPUBindGroupLayoutEntry` has no `count` member —
 * so `1` is the only count that has a WebGPU spelling. The `u32::MAX` sentinel
 * gets a message of its own rather than falling into the general one, because
 * it is a different request: "as many as this device can" is the portable
 * bindless declaration and a caller writing it wants a bindless page, where a
 * caller writing `64` wants a fixed array. Accepting either and building a
 * one-descriptor binding is the worst outcome available here, and it is the
 * one the browser could not report: every later write to slot 1 upward names a
 * descriptor that does not exist, and the error arrives against the *bind
 * group*.
 *
 * **THE ENTRIES KEEP THEIR ORDER**, which is `gpu-stream.js`'s doing and this
 * loop's to preserve. What this module does *not* re-check — the seam's own
 * `check_entries` rules — is set out in `binding.js` beside
 * {@link webgpuShaderStageFor}, along with which side does check each of them.
 *
 * @param {object} state The replayer's mutable state.
 * @param {bigint} sequence
 * @param {{ layout: { index: number, generation: number },
 *           label: string | null,
 *           entries: Array<{ binding: number, visibility: string[],
 *                            kind: object, count: number,
 *                            flags: string[] }> }} command
 */
export function createBindGroupLayout(state, sequence, command) {
  const named = `bind group layout ${command.layout.index}.${command.layout.generation} (command ${sequence})`;
  if (!state.device) {
    state.errors.push(`${named} was created before any device opened`);
    return;
  }
  const entries = [];
  for (const entry of command.entries) {
    const at = `binding ${entry.binding}`;
    if (entry.flags.length > 0) {
      state.errors.push(
        `${named} sets ${entry.flags
          .map((flag) => `BindingFlags::${flag}`)
          .join(' | ')} on ${at}, and WebGPU has no bindless model at all: ` +
          'every one of them needs Features::DESCRIPTOR_INDEXING, which no ' +
          'WebGPU device reports'
      );
      return;
    }
    if (entry.count === BINDING_COUNT_DEVICE_MAX) {
      state.errors.push(
        `${named} asks for as many descriptors as the device can hold on ${at} ` +
          '(the u32::MAX count), and WebGPU has no binding arrays: a ' +
          'GPUBindGroupLayoutEntry has no count member, so there is no number ' +
          'the sentinel could resolve to'
      );
      return;
    }
    if (entry.count !== 1) {
      state.errors.push(
        `${named} asks for ${entry.count} descriptors on ${at}, and WebGPU has ` +
          'no binding arrays: a GPUBindGroupLayoutEntry has no count member, ' +
          'and one descriptor is not what was asked for'
      );
      return;
    }
    const visibility = webgpuShaderStageFor(entry.visibility);
    if (visibility.unsatisfiable.length > 0) {
      state.errors.push(
        `${named} makes ${at} visible to ${visibility.unsatisfiable.join(', ')}, ` +
          'which WebGPU has no GPUShaderStage bit for'
      );
      return;
    }
    const layout = webgpuBindingLayoutFor(entry.kind);
    if (layout.reason !== null) {
      state.errors.push(`${named} ${at} ${layout.reason}`);
      return;
    }
    entries.push({
      binding: entry.binding,
      visibility: visibility.bits,
      ...layout.layout,
    });
  }
  let made;
  try {
    made = state.device.createBindGroupLayout({
      // No label rather than an empty one, as `createBuffer` passes it.
      ...(command.label === null ? {} : { label: command.label }),
      entries,
    });
  } catch (error) {
    state.errors.push(`${named} could not be created: ${String(error)}`);
    return;
  }
  state.bindGroupLayouts.insert(command.layout, made);
}

/**
 * Lets go of a bind-group layout.
 *
 * **LETTING GO IS THE WHOLE OF THE RELEASE**, as it is for a sampler and a
 * view: a `GPUBindGroupLayout` has no `destroy()` — it is a description rather
 * than an allocation — so there is nothing to call.
 *
 * A destroy naming nothing live is a no-op in both of its ways, and here that
 * is the **ordinary** path rather than an edge one: every layout
 * {@link createBindGroupLayout} refuses above leaves its handle empty, and the
 * caller that pre-allocated the handle destroys it all the same.
 *
 * @param {object} state The replayer's mutable state.
 * @param {{ layout: { index: number, generation: number } }} command
 */
export function destroyBindGroupLayout(state, command) {
  state.bindGroupLayouts.remove(command.layout);
}

/**
 * Creates a bind group on the open device and files it under the handle wasm
 * allocated.
 *
 * `createBindGroupLayout`'s shape once more — synchronous, no reply, every
 * failure into `Replayer#takeError` — and **the first creation that reads
 * four tables**: the layout out of `state.bindGroupLayouts`, and each
 * entry's resource out of `state.buffers`, `state.imageViews` or
 * `state.samplers`. A handle carries no kind, so the entry's discriminant is
 * the only thing that says which table an id indexes; a stale one, one never
 * created, or one resolved against the wrong table is a failure named by which
 * resource and which kind.
 *
 * Three things WebGPU cannot express are refused rather than smoothed over,
 * each because the seam can say it and WebGPU cannot:
 *
 *   * **a `Some` `variableCount`** — a runtime-sized array. WGSL has none, and a
 *     `variableCount` could only pair with a `VARIABLE_COUNT` layout, which
 *     `createBindGroupLayout` already refuses — so this never reaches a layout
 *     this replayer holds, and the honest answer is to refuse it here too.
 *   * **a non-zero `array_index`** — the bindless write path. WebGPU indexes a
 *     bind group by `binding` only; a `GPUBindGroupEntry` has no array-index
 *     concept, and `createBindGroupLayout` refuses every layout with a `count`
 *     above one, so no layout this replayer holds could accept an element past
 *     the first. This is a genuine "WebGPU cannot do it" case, handled like the
 *     others.
 *   * **the whole layout, never one entry** — a bind group missing one of its
 *     bindings is a different group WebGPU refuses at the draw, so the loop
 *     returns on the first entry it cannot resolve.
 *
 * The `WHOLE_BUFFER` sentinel resolves here, to an *absent*
 * `GPUBufferBinding.size` — see {@link BUFFER_BINDING_WHOLE} for why that is the
 * right resolution where `lod_max`'s was not.
 *
 * @param {object} state The replayer's mutable state.
 * @param {bigint} sequence
 * @param {{ group: { index: number, generation: number },
 *           label: string | null,
 *           layout: { index: number, generation: number },
 *           entries: Array<{ binding: number, arrayIndex: number,
 *                            resource: object }>,
 *           variableCount: number | null }} command
 */
export function createBindGroup(state, sequence, command) {
  const named = `bind group ${command.group.index}.${command.group.generation} (command ${sequence})`;
  if (!state.device) {
    state.errors.push(`${named} was created before any device opened`);
    return;
  }
  if (command.variableCount !== null) {
    state.errors.push(
      `${named} sets variable_count ${command.variableCount}, and WebGPU has no ` +
        'runtime-sized arrays: a layout that could accept one would carry ' +
        'BindingFlags::VARIABLE_COUNT, which this backend refuses at layout creation'
    );
    return;
  }
  const layout = state.bindGroupLayouts.get(command.layout);
  if (layout === undefined) {
    state.errors.push(
      `${named} is against layout ${command.layout.index}.${command.layout.generation}, ` +
        'which this replayer holds no live bind group layout under'
    );
    return;
  }
  const entries = [];
  for (const entry of command.entries) {
    const at = `binding ${entry.binding}`;
    if (entry.arrayIndex !== 0) {
      state.errors.push(
        `${named} writes array index ${entry.arrayIndex} on ${at}, and WebGPU ` +
          'indexes a bind group by binding only: a GPUBindGroupEntry has no ' +
          'array-index concept, and no layout this backend builds has a count above one'
      );
      return;
    }
    const resource = bindGroupResourceFor(state, named, at, entry.resource);
    if (resource === undefined) return;
    entries.push({ binding: entry.binding, resource });
  }
  let made;
  try {
    made = state.device.createBindGroup({
      // No label rather than an empty one, as `createBuffer` passes it.
      ...(command.label === null ? {} : { label: command.label }),
      layout,
      entries,
    });
  } catch (error) {
    state.errors.push(`${named} could not be created: ${String(error)}`);
    return;
  }
  state.bindGroups.insert(command.group, made);
}

/**
 * The `GPUBindGroupEntry.resource` a decoded `BindingResource` becomes, or
 * `undefined` after recording why it becomes none.
 *
 * The discriminant is what says which table a handle indexes — a buffer, a view
 * and a sampler may hold identical bits — so each shape resolves against exactly
 * one of them and a miss names both the resource and its kind. Returning
 * `undefined` rather than throwing keeps a bind group naming a stale handle to
 * the error queue, which is `createImageView`'s judgement applied to three
 * tables at once.
 *
 * @param {object} state The replayer's mutable state.
 * @param {string} named The bind group, for the message.
 * @param {string} at The binding, for the message.
 * @param {{ name: string, buffer?: object, offset?: bigint, size?: bigint,
 *           view?: object, sampler?: object }} resource
 * @returns {object | undefined}
 */
function bindGroupResourceFor(state, named, at, resource) {
  switch (resource.name) {
    case 'Buffer': {
      const buffer = state.buffers.get(resource.buffer);
      if (buffer === undefined) {
        state.errors.push(
          `${named} binds buffer ${resource.buffer.index}.${resource.buffer.generation} on ${at}, ` +
            'which this replayer holds no live buffer under'
        );
        return undefined;
      }
      if (resource.offset > MAX_BUFFER_BINDING) {
        state.errors.push(
          `${named} binds ${at} at offset ${resource.offset}, which is past the largest a GPUSize64 carries exactly`
        );
        return undefined;
      }
      // The sentinel becomes an *absent* size member, which is how WebGPU
      // spells "to the end" — see BUFFER_BINDING_WHOLE. Spread rather than
      // assigned, so it is absent and not a member holding `undefined`.
      if (
        resource.size !== BUFFER_BINDING_WHOLE &&
        resource.size > MAX_BUFFER_BINDING
      ) {
        state.errors.push(
          `${named} binds ${at} with size ${resource.size}, which is past the largest a GPUSize64 carries exactly`
        );
        return undefined;
      }
      return {
        buffer,
        offset: Number(resource.offset),
        ...(resource.size === BUFFER_BINDING_WHOLE
          ? {}
          : { size: Number(resource.size) }),
      };
    }
    case 'ImageView': {
      const view = state.imageViews.get(resource.view);
      if (view === undefined) {
        state.errors.push(
          `${named} binds image view ${resource.view.index}.${resource.view.generation} on ${at}, ` +
            'which this replayer holds no live image view under'
        );
        return undefined;
      }
      return view;
    }
    // The last shape, spelled out rather than left to a `default`: a variant
    // added tomorrow must not be bound as a sampler by accident.
    case 'Sampler': {
      const sampler = state.samplers.get(resource.sampler);
      if (sampler === undefined) {
        state.errors.push(
          `${named} binds sampler ${resource.sampler.index}.${resource.sampler.generation} on ${at}, ` +
            'which this replayer holds no live sampler under'
        );
        return undefined;
      }
      return sampler;
    }
    default:
      state.errors.push(
        `${named} binds a BindingResource::${resource.name} on ${at}, which this backend has no GPUBindGroupEntry resource for`
      );
      return undefined;
  }
}

/**
 * Lets go of a bind group.
 *
 * **LETTING GO IS THE WHOLE OF THE RELEASE**, as it is for a sampler, a view
 * and a layout: a `GPUBindGroup` has no `destroy()` — it is a description of a
 * binding rather than an allocation of its own — so there is nothing to call.
 *
 * A destroy naming nothing live is a no-op in both of its ways, exactly as
 * every other destroy here.
 *
 * @param {object} state The replayer's mutable state.
 * @param {{ group: { index: number, generation: number } }} command
 */
export function destroyBindGroup(state, command) {
  state.bindGroups.remove(command.group);
}
