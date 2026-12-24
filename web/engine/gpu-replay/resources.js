// Buffer, image, image-view, sampler, and query-set creation and destruction
// handlers for `Replayer`.

import {
  TEXTURE_DIMENSION,
  VIEW_DIMENSION,
  attachmentPlanesFor,
  subresourceCount,
  webgpuTextureAspectFor,
  webgpuTextureFormatFor,
} from './format.js';
import {
  SAMPLER_COMPARE_FUNCTION,
  SAMPLER_FILTER,
  webgpuAddressModesFor,
  webgpuMaxAnisotropyFor,
} from './sampler.js';
import { webgpuBufferUsageFor, webgpuTextureUsageFor } from './usage.js';

/**
 * Creates a buffer on the open device and files it under the handle wasm
 * allocated.
 *
 * Synchronous, as the surface pair is: `createBuffer` answers in the call.
 * There is no reply either — the handle came in with the command — so
 * everything that can go wrong goes to `Replayer#takeError`, which is
 * where that choice is argued. Four things can, and each is refused *before*
 * the browser is asked except the last:
 *
 *   * no device. `Device::create_buffer` is a device method, so a stream that
 *     carries one before its `RequestDevice` has settled is asking this
 *     replayer for something it has not got. Recording it is what makes an
 *     ordering bug visible at the command that was too early.
 *   * a usage flag or a memory location with nothing behind it in WebGPU —
 *     see {@link webgpuBufferUsageFor}, which names the flag.
 *   * a size no `GPUSize64` can carry exactly. The wire's size is a `u64` and
 *     WebGPU's is a JavaScript number, so anything past
 *     `Number.MAX_SAFE_INTEGER` would be passed on rounded — a buffer of a
 *     size nobody asked for, created successfully. Refused with the number
 *     written out, rather than silently made a little smaller or larger.
 *   * a `createBuffer` that throws. Most WebGPU failures do not throw — an
 *     invalid usage combination or a size over `maxBufferSize` is reported
 *     asynchronously, which is what the `uncapturederror` listener in
 *     `requestDevice` (`presentation.js`) is for — but an allocation failure
 *     may, and a throw out of `replay` here would take the frame down for the
 *     reason `Replayer#takeError` says it must not.
 *
 * @param {object} state The replayer's mutable state.
 * @param {bigint} sequence
 * @param {{ buffer: { index: number, generation: number },
 *           label: string | null, size: bigint, usage: string[],
 *           memory: string }} command
 */
export function createBuffer(state, sequence, command) {
  const named = `buffer ${command.buffer.index}.${command.buffer.generation} (command ${sequence})`;
  if (!state.device) {
    state.errors.push(`${named} was created before any device opened`);
    return;
  }
  const usage = webgpuBufferUsageFor(command.usage, command.memory);
  if (usage.unsatisfiable.length > 0) {
    state.errors.push(
      `${named} asks for ${usage.unsatisfiable.join(', ')}, which WebGPU has no GPUBufferUsage bit for`
    );
    return;
  }
  if (command.size > BigInt(Number.MAX_SAFE_INTEGER)) {
    state.errors.push(
      `${named} asks for ${command.size} bytes, which is past the largest size a GPUSize64 carries exactly`
    );
    return;
  }
  let buffer;
  try {
    buffer = state.device.createBuffer({
      // A descriptor with no label passes none rather than an empty one, as
      // `requestDevice` does. WebGPU cannot tell the two apart afterwards —
      // `GPUObjectBase.label` is `''` either way — but what is sent is still
      // what the seam said.
      ...(command.label === null ? {} : { label: command.label }),
      size: Number(command.size),
      usage: usage.bits,
    });
  } catch (error) {
    state.errors.push(`${named} could not be created: ${String(error)}`);
    return;
  }
  state.buffers.insert(command.buffer, buffer);
}

/**
 * Destroys a buffer and lets go of its slot.
 *
 * `GPUBuffer.destroy()` is the release — it drops the allocation at once
 * rather than waiting for the object to be collected, which is the whole
 * point of an explicit destroy on this seam — and the slot goes with it so
 * nothing can reach a destroyed buffer through its handle.
 *
 * A DESTROY THAT NAMES NOTHING LIVE IS A NO-OP, in both of the ways it can:
 * an empty slot, which the crate docs make legal because `crcbl-render`
 * destroys a handle whose creation returned an `Err`, and a slot holding a
 * *different generation*, which is a handle whose index has since been
 * reissued. `HandleTable#remove` answers `undefined` for both, which is
 * why this reads as one branch rather than two.
 *
 * @param {object} state The replayer's mutable state.
 * @param {{ buffer: { index: number, generation: number } }} command
 */
export function destroyBuffer(state, command) {
  state.buffers.remove(command.buffer)?.destroy();
}

/**
 * Creates a texture on the open device and files it under the handle wasm
 * allocated.
 *
 * `createBuffer`'s shape in every respect — synchronous, no reply, every
 * failure into `Replayer#takeError` — with two refusals of its own that
 * the buffer pair has no equivalent of, and one it deliberately does not make:
 *
 *   * a `Format` this device cannot use, or that `format.js` has no
 *     `GPUTextureFormat` for at all. See {@link webgpuTextureFormatFor}, which
 *     is where the choice to refuse here rather than let the browser refuse is
 *     argued.
 *   * an `ImageType` `TEXTURE_DIMENSION` has no `dimension` for, which is a
 *     decoder that has grown a variant that table has not. Refused rather than
 *     defaulted to `'2d'`, because `depth_or_layers` means the depth on a `D3`
 *     and the layer count on everything else — so a guess here turns a volume
 *     into a stack of slices with nothing downstream able to tell.
 *   * **`mip_levels` and `samples` are passed on exactly as they arrived, zero
 *     included.** The fixture carries a descriptor with both at zero, and no
 *     device accepts either; that is a descriptor the browser refuses rather
 *     than a stream this replayer should second-guess, which is the same
 *     judgement `createBuffer` makes about a size no device will allocate.
 *
 * @param {object} state The replayer's mutable state.
 * @param {bigint} sequence
 * @param {{ image: { index: number, generation: number },
 *           label: string | null, imageType: string,
 *           extent: { width: number, height: number, depthOrLayers: number },
 *           format: string, mipLevels: number, samples: number,
 *           usage: string[] }} command
 */
export function createImage(state, sequence, command) {
  const named = `image ${command.image.index}.${command.image.generation} (command ${sequence})`;
  if (!state.device) {
    state.errors.push(`${named} was created before any device opened`);
    return;
  }
  const dimension = TEXTURE_DIMENSION[command.imageType];
  if (dimension === undefined) {
    state.errors.push(
      `${named} asks for ImageType::${command.imageType}, which is no GPUTextureDimension`
    );
    return;
  }
  const format = webgpuTextureFormatFor(command.format, state.device.features);
  if (format.reason !== null) {
    state.errors.push(`${named} ${format.reason}`);
    return;
  }
  const usage = webgpuTextureUsageFor(command.usage);
  if (usage.unsatisfiable.length > 0) {
    state.errors.push(
      `${named} asks for ${usage.unsatisfiable.join(', ')}, which WebGPU has no GPUTextureUsage bit for`
    );
    return;
  }
  let texture;
  try {
    texture = state.device.createTexture({
      // No label rather than an empty one, as `createBuffer` passes it.
      ...(command.label === null ? {} : { label: command.label }),
      dimension,
      size: {
        width: command.extent.width,
        height: command.extent.height,
        // The seam's one number under WebGPU's name for the same one. See
        // `TEXTURE_DIMENSION` for why that is a translation rather than a
        // coincidence.
        depthOrArrayLayers: command.extent.depthOrLayers,
      },
      format: format.name,
      mipLevelCount: command.mipLevels,
      sampleCount: command.samples,
      usage: usage.bits,
    });
  } catch (error) {
    state.errors.push(`${named} could not be created: ${String(error)}`);
    return;
  }
  state.images.insert(command.image, texture);
}

/**
 * Destroys an image and lets go of its slot.
 *
 * `destroyBuffer`'s twin exactly, including both no-ops: an empty slot and a
 * slot holding a different generation are the same one branch, because
 * `HandleTable#remove` answers `undefined` for both.
 *
 * **IT DOES NOT TOUCH THIS IMAGE'S VIEWS**, which is a decision rather than an
 * omission. WebGPU makes every view of a destroyed texture unusable on its
 * own, so there is nothing here that needs doing; and the stream carries a
 * `DestroyImageView` for each view the caller made, so releasing them here
 * would let go of slots the far side still believes in and whose ids it will
 * destroy in their own command.
 *
 * @param {object} state The replayer's mutable state.
 * @param {{ image: { index: number, generation: number } }} command
 */
export function destroyImage(state, command) {
  const texture = state.images.remove(command.image);
  // A swapchain's own texture is released by its swapchain and by nothing
  // else. Destroying an offscreen ring slot here would take a texture the
  // engine is still being handed every few frames; a canvas texture expires
  // on its own when the task that acquired it returns, so there is nothing to
  // release either. Both are the handle being forgotten and no more.
  if (texture !== undefined && !state.swapchainImages.has(texture)) {
    texture.destroy();
  }
}

/**
 * Creates a view of an image this replayer already holds, and files it under
 * the handle wasm allocated.
 *
 * **THE ONE CREATION THAT READS A TABLE**, which is the whole of what makes it
 * different from the three before it: a `GPUTextureView` comes from
 * `GPUTexture.createView` and not from the device, so the image handle in the
 * descriptor has to resolve to something live before there is anything to call
 * at all.
 *
 * A HANDLE THAT RESOLVES TO NOTHING GOES TO THE ERROR QUEUE AND DOES NOT
 * THROW, which is `Replayer#takeError`'s argument applied to the one
 * case that most looks like it deserves a throw. It covers three faults at
 * once — an image nothing ever created, one already destroyed, and a
 * generation the slot has moved past — and all three are a far side that got
 * its ordering wrong mid-frame, which is precisely the case that class says
 * must not take the rest of the frame down with it. A throw would abandon
 * every command after this one, including draws that have nothing to do with
 * this view; and there is no reply to send, because wasm allocated the view's
 * handle and moved on.
 *
 * THE SUBRESOURCE RANGE IS WHERE THE SENTINEL RESOLVES. See
 * {@link subresourceCount}: `ImageSubresourceRange::ALL` reaches WebGPU as an
 * *absent* member, which is how it spells "the rest", and passing the
 * `4294967295` on the wire would be refused outright.
 *
 * @param {object} state The replayer's mutable state.
 * @param {bigint} sequence
 * @param {{ view: { index: number, generation: number },
 *           label: string | null,
 *           image: { index: number, generation: number },
 *           viewType: string, format: string,
 *           range: { aspect: string[], baseMip: number, mipCount: number,
 *                    baseLayer: number, layerCount: number } }} command
 */
export function createImageView(state, sequence, command) {
  const named = `image view ${command.view.index}.${command.view.generation} (command ${sequence})`;
  if (!state.device) {
    state.errors.push(`${named} was created before any device opened`);
    return;
  }
  const image = state.images.get(command.image);
  if (image === undefined) {
    state.errors.push(
      `${named} views image ${command.image.index}.${command.image.generation}, ` +
        'which this replayer holds no live image under'
    );
    return;
  }
  const dimension = VIEW_DIMENSION[command.viewType];
  if (dimension === undefined) {
    state.errors.push(
      `${named} asks for ImageViewType::${command.viewType}, which is no GPUTextureViewDimension`
    );
    return;
  }
  const format = webgpuTextureFormatFor(command.format, state.device.features);
  if (format.reason !== null) {
    state.errors.push(`${named} ${format.reason}`);
    return;
  }
  const aspect = webgpuTextureAspectFor(command.range.aspect);
  if (aspect.reason !== null) {
    state.errors.push(`${named} ${aspect.reason}`);
    return;
  }
  const mipLevelCount = subresourceCount(command.range.mipCount);
  const arrayLayerCount = subresourceCount(command.range.layerCount);
  let view;
  try {
    view = image.createView({
      ...(command.label === null ? {} : { label: command.label }),
      dimension,
      format: format.name,
      aspect: aspect.aspect,
      baseMipLevel: command.range.baseMip,
      // Spread rather than assigned, so that the sentinel is an *absent*
      // member and not a member holding `undefined`. WebIDL treats the two
      // alike, and a reader of a recorded descriptor does not.
      ...(mipLevelCount === undefined ? {} : { mipLevelCount }),
      baseArrayLayer: command.range.baseLayer,
      ...(arrayLayerCount === undefined ? {} : { arrayLayerCount }),
    });
  } catch (error) {
    state.errors.push(`${named} could not be created: ${String(error)}`);
    return;
  }
  state.imageViews.insert(command.view, view);
  state.viewPlanes.set(
    view,
    attachmentPlanesFor(command.format, aspect.aspect)
  );
}

/**
 * Lets go of an image view.
 *
 * **LETTING GO IS THE WHOLE OF THE RELEASE**, and that is WebGPU rather than a
 * shortcut: a `GPUTextureView` has no `destroy()` — it holds no allocation of
 * its own, it is a description of one — so there is nothing to call and
 * dropping the reference is everything there is to do. `destroySurface` is
 * the same shape for the same kind of reason.
 *
 * A destroy naming nothing live is a no-op in both of its ways, exactly as
 * every other destroy here.
 *
 * @param {object} state The replayer's mutable state.
 * @param {{ view: { index: number, generation: number } }} command
 */
export function destroyImageView(state, command) {
  state.imageViews.remove(command.view);
}

/**
 * Creates a sampler on the open device and files it under the handle wasm
 * allocated.
 *
 * `createBuffer`'s shape once more — synchronous, no reply, every failure
 * into `Replayer#takeError` — and the creation with the *most* to decide
 * before the browser is asked, because a `GPUSamplerDescriptor`'s members are
 * a different shape from the seam's in three places. Each refusal is argued
 * where the table or the function that makes it is: an address mode WebGPU has
 * no word for at all ({@link webgpuAddressModesFor}); an anisotropy no
 * `GPUSize32` can carry, or one WebGPU forbids beside these filters
 * ({@link webgpuMaxAnisotropyFor}); and a filter or comparison name no table
 * in `sampler.js` claims, which is a decoder that has grown a variant that
 * module has not.
 *
 * **A NON-FINITE CLAMP IS REFUSED HERE RATHER THAN LEFT TO THE BROWSER.**
 * `lodMinClamp` and `lodMaxClamp` are WebIDL `float`s, and WebIDL refuses a
 * NaN or an infinity for one with a `TypeError` naming neither the member nor
 * the value — thrown out of `createSampler`, which this function would then
 * report as "could not be created" and nothing more. Every `f32` bit pattern
 * is a value the wire form claims, so the encoder carries them; this is the
 * half that has to say which of them WebGPU cannot hold.
 *
 * **`lod_max`'s SENTINEL RESOLVES HERE, AND IT RESOLVES TO ITSELF.**
 * `SamplerDesc::default` sets it to `f32::MAX` meaning "no limit", and the
 * rule `docs/browser.md` sets is that a sentinel crosses
 * verbatim and the replayer resolves it. What it must **not** resolve to is an
 * absent member, which is how {@link subresourceCount} spells
 * `ImageSubresourceRange::ALL` and which is exactly wrong here: WebGPU's
 * default for an absent `lodMaxClamp` is a *number*, not "the rest", so
 * omitting the member would silently replace "no limit" with a clamp — and a
 * mip clamp is not a value anything downstream reports, so every sampler in
 * the engine would quietly stop reaching its smallest mips with nothing
 * anywhere to attribute it to. Both clamps are therefore always written.
 *
 * @param {object} state The replayer's mutable state.
 * @param {bigint} sequence
 * @param {{ sampler: { index: number, generation: number },
 *           label: string | null, magFilter: string, minFilter: string,
 *           mipFilter: string, addressMode: string[], lodMin: number,
 *           lodMax: number, anisotropy: number,
 *           compare: string | null }} command
 */
export function createSampler(state, sequence, command) {
  const named = `sampler ${command.sampler.index}.${command.sampler.generation} (command ${sequence})`;
  if (!state.device) {
    state.errors.push(`${named} was created before any device opened`);
    return;
  }
  // Named `mipmapFilter` from here on, which is WebGPU's spelling of the
  // seam's `mip_filter` — see `SAMPLER_FILTER` for what a straight-through
  // name would cost.
  const [magFilter, minFilter, mipmapFilter] = [
    command.magFilter,
    command.minFilter,
    command.mipFilter,
  ].map((mode) => SAMPLER_FILTER[mode]);
  if (
    magFilter === undefined ||
    minFilter === undefined ||
    mipmapFilter === undefined
  ) {
    state.errors.push(
      `${named} asks for FilterMode::${command.magFilter}/${command.minFilter}/${command.mipFilter},` +
        ' one of which is no GPUFilterMode'
    );
    return;
  }
  const address = webgpuAddressModesFor(command.addressMode);
  if (address.reason !== null) {
    state.errors.push(`${named} ${address.reason}`);
    return;
  }
  for (const [clamp, field] of [
    [command.lodMin, 'lod_min'],
    [command.lodMax, 'lod_max'],
  ]) {
    if (!Number.isFinite(clamp)) {
      state.errors.push(
        `${named} asks for ${field} ${clamp}, which is no GPUSamplerDescriptor clamp`
      );
      return;
    }
  }
  const anisotropy = webgpuMaxAnisotropyFor(command.anisotropy, [
    magFilter,
    minFilter,
    mipmapFilter,
  ]);
  if (anisotropy.reason !== null) {
    state.errors.push(`${named} ${anisotropy.reason}`);
    return;
  }
  // `null` is the absent comparison and stays absent; anything else has to be
  // a name this table claims, because `GPUCompareFunction` is an enum and a
  // string outside it is a `TypeError` rather than a default.
  const compare =
    command.compare === null
      ? undefined
      : SAMPLER_COMPARE_FUNCTION[command.compare];
  if (command.compare !== null && compare === undefined) {
    state.errors.push(
      `${named} asks for CompareOp::${command.compare}, which is no GPUCompareFunction`
    );
    return;
  }
  let sampler;
  try {
    sampler = state.device.createSampler({
      // No label rather than an empty one, as `createBuffer` passes it.
      ...(command.label === null ? {} : { label: command.label }),
      addressModeU: address.modes[0],
      addressModeV: address.modes[1],
      addressModeW: address.modes[2],
      magFilter,
      minFilter,
      mipmapFilter,
      lodMinClamp: command.lodMin,
      // Always written, never omitted — see this function's docs for what an
      // absent member would substitute for "no limit".
      lodMaxClamp: command.lodMax,
      maxAnisotropy: anisotropy.maxAnisotropy,
      // Spread rather than assigned, so an absent comparison is an *absent*
      // member and not one holding `undefined`. WebIDL treats the two alike
      // and a reader of a recorded descriptor does not — the same care
      // `createImageView` takes with the range's counts.
      ...(compare === undefined ? {} : { compare }),
    });
  } catch (error) {
    state.errors.push(`${named} could not be created: ${String(error)}`);
    return;
  }
  state.samplers.insert(command.sampler, sampler);
}

/**
 * Lets go of a sampler.
 *
 * **LETTING GO IS THE WHOLE OF THE RELEASE**, as it is for a view and for a
 * surface's context: a `GPUSampler` has no `destroy()` — it holds no
 * allocation of its own, it is a piece of filter state — so there is nothing
 * to call.
 *
 * A destroy naming nothing live is a no-op in both of its ways, exactly as
 * every other destroy here.
 *
 * @param {object} state The replayer's mutable state.
 * @param {{ sampler: { index: number, generation: number } }} command
 */
export function destroySampler(state, command) {
  state.samplers.remove(command.sampler);
}

/**
 * Creates a `GPUQuerySet` and files it under the handle wasm allocated.
 *
 * {@link createBuffer}'s shape — synchronous, no reply, every failure
 * to the error queue — with one refusal of its own beside the usual three.
 *
 * **`GPUQueryType` IS EXACTLY `'occlusion'` AND `'timestamp'`**, so a
 * `PipelineStatistics` set has nothing to become and is refused by name.
 *
 * `'occlusion'` needs no `GPUFeatureName`, so nothing here consults the
 * device's features for it: every device this replayer opens serves it.
 * `'timestamp'` needs `'timestamp-query'`, and `createQuerySet` on a device
 * without it throws — refused by name here instead, so the reason names the
 * command rather than arriving as an uncaught validation error a frame later.
 * The seam refuses the same set on the same flag before it is encoded, so this
 * is the two halves agreeing rather than one of them deciding.
 *
 * @param {object} state The replayer's mutable state.
 * @param {bigint} sequence
 * @param {{ set: { index: number, generation: number }, label: string | null,
 *           kind: string, count: number }} command
 */
export function createQuerySet(state, sequence, command) {
  const named = `query set ${command.set.index}.${command.set.generation} (command ${sequence})`;
  if (!state.device) {
    state.errors.push(`${named} was created before any device opened`);
    return;
  }
  if (command.kind !== 'Occlusion' && command.kind !== 'Timestamp') {
    state.errors.push(
      `${named} asks for a ${command.kind} query set, and GPUQueryType is exactly ` +
        "'occlusion' and 'timestamp', so there is no such set to create"
    );
    return;
  }
  if (
    command.kind === 'Timestamp' &&
    !state.device.features?.has('timestamp-query')
  ) {
    state.errors.push(
      `${named} asks for a timestamp query set, and this device opened without the ` +
        "'timestamp-query' feature"
    );
    return;
  }
  let set;
  try {
    set = state.device.createQuerySet({
      ...(command.label === null ? {} : { label: command.label }),
      type: command.kind === 'Timestamp' ? 'timestamp' : 'occlusion',
      count: command.count,
    });
  } catch (error) {
    state.errors.push(`${named} could not be created: ${String(error)}`);
    return;
  }
  state.querySets.insert(command.set, { set, count: command.count });
}

/**
 * Destroys a query set and lets go of its slot.
 *
 * `GPUQuerySet.destroy()` is the release, exactly as it is for a buffer, and a
 * destroy naming nothing live is a no-op in both of its ways — an empty slot
 * and a stale generation. The empty slot is the ordinary case here rather than
 * an edge one: a caller that asked for a timestamp set got an `Err` from the
 * seam and still destroys the handle it pre-allocated.
 *
 * @param {object} state The replayer's mutable state.
 * @param {{ set: { index: number, generation: number } }} command
 */
export function destroyQuerySet(state, command) {
  state.querySets.remove(command.set)?.set.destroy();
}
