// Copy, clear, buffer-write, submit, and readback handlers for `Replayer`.

import {
  BLOCK_FOOTPRINT,
  DEPTH_STENCIL_COPY,
  GPU_MAP_READ,
  copyOrigin,
} from './copy.js';
import { webgpuTextureAspectFor } from './format.js';

/**
 * The shared buffer↔texture copy layout — the mapping both
 * {@link copyImageToBuffer} and {@link copyBufferToImage}
 * need, resolved once from a `crcbl_hal::BufferImageCopy`.
 *
 * THE 256-BYTE TRAP. `BufferImageCopy::buffer_row_length` is in TEXELS (`0` =
 * tightly packed), and WebGPU's `bytesPerRow` is in BYTES and must be a
 * multiple of `COPY_BYTES_PER_ROW_ALIGNMENT` (`copy.js`). So the texel pitch is
 * converted through the format's block footprint here, and the result is
 * passed through UNPADDED: padding it would change the buffer layout the other
 * side expects, so a misaligned pitch is left for WebGPU to refuse on
 * `uncapturederror` rather than silently repaired. The copy-chain probe picks
 * a 64×64 `rgba8unorm` texture precisely so its natural row is 64 × 4 = 256
 * bytes, already aligned, and the happy path needs no padding at all.
 *
 * AND THE CONVERSION IS IN BLOCKS, WHICH IS NOT THE SAME STATEMENT. WebGPU
 * measures a buffer layout's two pitches in whole texel blocks and the seam
 * measures both in texels, so a block-compressed format's row is a quarter of
 * the texels it names — {@link BLOCK_FOOTPRINT} carries the extent to divide
 * by, and carries `1 × 1` for every uncompressed format so the one formula
 * covers them too. The copy `size` is the exception and stays in TEXELS: it is
 * a `GPUExtent3D`, which WebGPU keeps in texels for every format.
 *
 * The texture side's origin comes from {@link copyOrigin}: a page's layer
 * arrives in `imageSubresource.baseLayer`, and WebGPU wants it in `origin.z`.
 *
 * THE ASPECT IS PART OF THE COPY, not decoration. A colour format has one
 * plane and `'all'` is the only aspect it accepts, so the colour path reads as
 * though the field were absent; a depth-stencil format accepts exactly one
 * named plane and rejects `'all'`, and which plane it is decides both the
 * footprint above and whether this direction is legal at all —
 * {@link DEPTH_STENCIL_COPY} is where those two facts live.
 *
 * Returns the `GPUImageCopyTexture`, the `GPUImageDataLayout` WITHOUT its
 * buffer — the caller adds the resolved buffer, whose role (source or
 * destination) and error wording differ by direction — and the copy size; or
 * pushes a device error naming `named` and returns `null` when the image is
 * unresolvable, its aspect is one WebGPU cannot spell, or the format and
 * aspect together have no copy in this direction.
 *
 * @param {object} state The replayer's mutable state.
 * @param {object} command
 * @param {string} named
 * @param {'source'|'destination'} role Which side of the copy the TEXTURE is
 *   — the direction a depth or stencil plane is permitted separately for.
 * @returns {{ texture: object,
 *   textureView: { texture: object, mipLevel: number,
 *     origin: { x: number, y: number, z: number }, aspect: string },
 *   bufferLayout: { offset: number, bytesPerRow: number, rowsPerImage: number },
 *   size: { width: number, height: number, depthOrArrayLayers: number } } | null}
 */
function textureCopyLayout(state, command, named, role) {
  const texture = state.images.get(command.image);
  if (texture === undefined) {
    state.errors.push(
      `${named} names image ${command.image.index}.${command.image.generation}, ` +
        'which this replayer holds no live image under'
    );
    return null;
  }
  const aspect = webgpuTextureAspectFor(command.imageSubresource.aspect);
  if (aspect.aspect === null) {
    state.errors.push(`${named} ${aspect.reason}`);
    return null;
  }
  const planes = DEPTH_STENCIL_COPY[texture.format];
  let block;
  if (planes === undefined) {
    block = BLOCK_FOOTPRINT[texture.format];
    if (block === undefined) {
      state.errors.push(
        `${named} touches a ${texture.format} texture, which has no block footprint ` +
          'this replayer can turn buffer_row_length into a bytesPerRow with'
      );
      return null;
    }
  } else if (aspect.aspect === 'all') {
    state.errors.push(
      `${named} resolves to the 'all' aspect of a ${texture.format} texture. A buffer↔texture ` +
        'copy of a depth-stencil format moves exactly one plane, so it must name the depth or ' +
        'the stencil one'
    );
    return null;
  } else if (planes[aspect.aspect] === undefined) {
    state.errors.push(
      `${named} names the ${aspect.aspect} plane of a ${texture.format} texture, which WebGPU ` +
        'copies in neither direction: depth24plus leaves its depth plane to the driver and so ' +
        'has no layout to lay a buffer out against, and a format without a stencil plane has ' +
        'no stencil aspect to copy'
    );
    return null;
  } else if (!planes[aspect.aspect][role]) {
    state.errors.push(
      `${named} makes the ${aspect.aspect} plane of a ${texture.format} texture the copy's ` +
        `${role}, which WebGPU's depth-stencil formats table does not permit — that plane ` +
        `copies in the other direction only`
    );
    return null;
  } else {
    // No depth-stencil format is block compressed, so a plane's block is one
    // texel wide and one texel tall and holds that plane's own byte count.
    block = { width: 1, height: 1, bytes: planes[aspect.aspect].bytes };
  }
  // `0` means tightly packed, so the pitch is the copy extent; otherwise the
  // caller's explicit one.
  const rowTexels =
    command.bufferRowLength === 0
      ? command.imageExtent.width
      : command.bufferRowLength;
  const imageTexelRows =
    command.bufferImageHeight === 0
      ? command.imageExtent.height
      : command.bufferImageHeight;
  // BOTH PITCHES ARRIVE IN TEXELS AND WEBGPU WANTS BLOCKS, so each is divided
  // by the format's block extent — by `1` for an uncompressed format, which is
  // why there is one formula here and not two. Rounded up rather than
  // truncated: a copy that reaches the image's edge may end in a partial
  // block, and a partial block still occupies a whole one in the buffer, so
  // truncating would hand WebGPU a `GPUSize32` short of a block per row.
  // The byte pitch is passed through UNPADDED — see the 256-byte trap above.
  const bytesPerRow = Math.ceil(rowTexels / block.width) * block.bytes;
  const rowsPerImage = Math.ceil(imageTexelRows / block.height);
  return {
    texture,
    textureView: {
      texture,
      mipLevel: command.imageSubresource.mip,
      origin: copyOrigin(command.imageSubresource, command.imageOffset),
      aspect: aspect.aspect,
    },
    bufferLayout: {
      offset: Number(command.bufferOffset),
      bytesPerRow,
      rowsPerImage,
    },
    size: {
      width: command.imageExtent.width,
      height: command.imageExtent.height,
      depthOrArrayLayers: command.imageExtent.depthOrLayers,
    },
  };
}

/**
 * Records an image→buffer copy on the implicit-current encoder — the readback
 * path's copy.
 *
 * The buffer is the copy's DESTINATION, so the TEXTURE is the copy's
 * `'source'` — which is the direction a depth plane is permitted separately
 * for, and the reason that word is passed down.
 * {@link textureCopyLayout} resolves the image side and the
 * 256-byte-trap layout. A missing encoder, an unresolvable buffer or image, or
 * a format and aspect with no readable footprint all go to the error queue.
 *
 * @param {object} state The replayer's mutable state.
 * @param {bigint} sequence
 * @param {object} command
 */
export function copyImageToBuffer(state, sequence, command) {
  const named = `image→buffer copy (command ${sequence})`;
  if (!state.currentEncoder) {
    state.errors.push(`${named} was recorded with no command encoder open`);
    return;
  }
  const buffer = state.buffers.get(command.buffer);
  if (buffer === undefined) {
    state.errors.push(
      `${named} copies into buffer ${command.buffer.index}.${command.buffer.generation}, ` +
        'which this replayer holds no live buffer under'
    );
    return;
  }
  const layout = textureCopyLayout(state, command, named, 'source');
  if (!layout) return;
  state.currentEncoder.copyTextureToBuffer(
    layout.textureView,
    { buffer, ...layout.bufferLayout },
    layout.size
  );
}

/**
 * Records a buffer→image copy on the implicit-current encoder — the upload
 * counterpart of {@link copyImageToBuffer}.
 *
 * The buffer is the copy's SOURCE, so the TEXTURE is the copy's
 * `'destination'` — and this is the direction WebGPU withholds from a float
 * depth plane, so a `depth32float` upload is refused here while the readback
 * above is not. {@link textureCopyLayout} resolves the image side and
 * the 256-byte-trap layout. `copyBufferToTexture` takes its arguments
 * (source = buffer layout, destination = texture view, size) in the OPPOSITE
 * order to `copyTextureToBuffer`. A missing encoder, an unresolvable buffer or
 * image, or a format and aspect with no writable footprint all go to the error
 * queue.
 *
 * @param {object} state The replayer's mutable state.
 * @param {bigint} sequence
 * @param {object} command
 */
export function copyBufferToImage(state, sequence, command) {
  const named = `buffer→image copy (command ${sequence})`;
  if (!state.currentEncoder) {
    state.errors.push(`${named} was recorded with no command encoder open`);
    return;
  }
  const buffer = state.buffers.get(command.buffer);
  if (buffer === undefined) {
    state.errors.push(
      `${named} copies from buffer ${command.buffer.index}.${command.buffer.generation}, ` +
        'which this replayer holds no live buffer under'
    );
    return;
  }
  const layout = textureCopyLayout(state, command, named, 'destination');
  if (!layout) return;
  state.currentEncoder.copyBufferToTexture(
    { buffer, ...layout.bufferLayout },
    layout.textureView,
    layout.size
  );
}

/**
 * Records an image→image copy on the implicit-current encoder.
 *
 * Both sides are textures — each with its own mip level, array layer and texel
 * origin — so this resolves the two images and maps straight to
 * `copyTextureToTexture`; there is no buffer layout and no 256-byte trap. Each
 * side's origin comes from {@link copyOrigin}, which is where the subresource's
 * array layer joins the offset's `z`. A missing encoder or an unresolvable
 * source or destination image goes to the error queue naming the handle,
 * distinctly by direction.
 *
 * @param {object} state The replayer's mutable state.
 * @param {bigint} sequence
 * @param {{ copy: { src: { index: number, generation: number },
 *   srcSubresource: { mip: number, baseLayer: number },
 *   srcOffset: { x: number, y: number, z: number },
 *   dst: { index: number, generation: number },
 *   dstSubresource: { mip: number, baseLayer: number },
 *   dstOffset: { x: number, y: number, z: number },
 *   extent: { width: number, height: number, depthOrLayers: number } } }} command
 */
export function copyImageToImage(state, sequence, command) {
  const named = `image→image copy (command ${sequence})`;
  if (!state.currentEncoder) {
    state.errors.push(`${named} was recorded with no command encoder open`);
    return;
  }
  const { copy } = command;
  const src = state.images.get(copy.src);
  if (src === undefined) {
    state.errors.push(
      `${named} copies from image ${copy.src.index}.${copy.src.generation}, ` +
        'which this replayer holds no live image under'
    );
    return;
  }
  const dst = state.images.get(copy.dst);
  if (dst === undefined) {
    state.errors.push(
      `${named} copies into image ${copy.dst.index}.${copy.dst.generation}, ` +
        'which this replayer holds no live image under'
    );
    return;
  }
  state.currentEncoder.copyTextureToTexture(
    {
      texture: src,
      mipLevel: copy.srcSubresource.mip,
      origin: copyOrigin(copy.srcSubresource, copy.srcOffset),
    },
    {
      texture: dst,
      mipLevel: copy.dstSubresource.mip,
      origin: copyOrigin(copy.dstSubresource, copy.dstOffset),
    },
    {
      width: copy.extent.width,
      height: copy.extent.height,
      depthOrArrayLayers: copy.extent.depthOrLayers,
    }
  );
}

/**
 * Records a buffer fill on the implicit-current encoder.
 *
 * WEBGPU HAS NO VALUED DEVICE-SIDE FILL. Its `clearBuffer` zeroes and nothing
 * else, so a `value` of `0` maps to `clearBuffer(buffer, offset, size)` and any
 * other value is a write this replayer refuses to the error queue — the same
 * judgement the `crcbl-wgpu` backend makes. A missing encoder or an
 * unresolvable buffer also goes to the error queue.
 *
 * @param {object} state The replayer's mutable state.
 * @param {bigint} sequence
 * @param {{ buffer: { index: number, generation: number }, offset: bigint,
 *   size: bigint, value: number }} command
 */
export function clearBuffer(state, sequence, command) {
  const named = `buffer clear (command ${sequence})`;
  if (!state.currentEncoder) {
    state.errors.push(`${named} was recorded with no command encoder open`);
    return;
  }
  const buffer = state.buffers.get(command.buffer);
  if (buffer === undefined) {
    state.errors.push(
      `${named} clears buffer ${command.buffer.index}.${command.buffer.generation}, ` +
        'which this replayer holds no live buffer under'
    );
    return;
  }
  state.currentEncoder.clearBuffer(
    buffer,
    Number(command.offset),
    Number(command.size)
  );
}

/**
 * Uploads bytes into a buffer through the queue — `Device::write_buffer`.
 *
 * ON THE QUEUE, NOT AN ENCODER. `write_buffer` is a `Device` method, not a
 * `CommandEncoder` one, so this needs `state.device` rather than an open
 * encoder — `queue.writeBuffer` submits its own copy directly, between frames
 * and without a command buffer. A write before any device opened, or of an
 * unresolvable buffer, goes to the error queue naming the handle rather than
 * throwing — {@link clearBuffer}'s judgement.
 *
 * The `u64` offset arrives as `BigInt` and is narrowed with `Number` for the
 * WebGPU call, exactly as {@link clearBuffer}'s is: an offset past
 * `Number.MAX_SAFE_INTEGER` is not one this seam produces. The bytes are the
 * `Uint8Array` the decoder read them into.
 *
 * @param {object} state The replayer's mutable state.
 * @param {bigint} sequence
 * @param {{ buffer: { index: number, generation: number }, offset: bigint,
 *   data: Uint8Array }} command
 */
export function writeBuffer(state, sequence, command) {
  const named = `buffer write (command ${sequence})`;
  if (!state.device) {
    state.errors.push(`${named} ran before any device opened`);
    return;
  }
  const buffer = state.buffers.get(command.buffer);
  if (buffer === undefined) {
    state.errors.push(
      `${named} writes buffer ${command.buffer.index}.${command.buffer.generation}, ` +
        'which this replayer holds no live buffer under'
    );
    return;
  }
  state.device.queue.writeBuffer(buffer, Number(command.offset), command.data);
}

/**
 * Records a buffer→buffer copy on the implicit-current encoder — the path a
 * dispatch's storage-buffer output takes to a host-readable buffer.
 *
 * On the encoder, NOT a pass: a copy is recorded between passes, so this needs
 * `state.currentEncoder` rather than an open pass. A missing encoder or an
 * unresolvable source or destination buffer goes to the error queue naming the
 * handle, {@link copyImageToBuffer}'s judgement.
 *
 * The three `u64` fields — the two offsets and the size — arrive as `BigInt`
 * and are narrowed with `Number` for the WebGPU call, exactly as
 * {@link copyImageToBuffer}'s `bufferOffset` is: a copy region past
 * `Number.MAX_SAFE_INTEGER` is not one this seam produces.
 *
 * @param {object} state The replayer's mutable state.
 * @param {bigint} sequence
 * @param {{ copy: { src: { index: number, generation: number },
 *           srcOffset: bigint, dst: { index: number, generation: number },
 *           dstOffset: bigint, size: bigint } }} command
 */
export function copyBufferToBuffer(state, sequence, command) {
  const named = `buffer→buffer copy (command ${sequence})`;
  if (!state.currentEncoder) {
    state.errors.push(`${named} was recorded with no command encoder open`);
    return;
  }
  const { copy } = command;
  const src = state.buffers.get(copy.src);
  if (src === undefined) {
    state.errors.push(
      `${named} copies from buffer ${copy.src.index}.${copy.src.generation}, ` +
        'which this replayer holds no live buffer under'
    );
    return;
  }
  const dst = state.buffers.get(copy.dst);
  if (dst === undefined) {
    state.errors.push(
      `${named} copies into buffer ${copy.dst.index}.${copy.dst.generation}, ` +
        'which this replayer holds no live buffer under'
    );
    return;
  }
  state.currentEncoder.copyBufferToBuffer(
    src,
    Number(copy.srcOffset),
    dst,
    Number(copy.dstOffset),
    Number(copy.size)
  );
}

/**
 * Submits command buffers to the device's one implicit queue.
 *
 * A NON-EMPTY `waits` OR `signals` IS REFUSED BY NAME. WebGPU serialises its
 * single queue and inserts hazard barriers itself, so it has no semaphores at
 * all — dropping a wait would be a silent synchronisation bug, and the engine's
 * real frame will carry them, so this is the loud refusal
 * the stream's conventions ask for rather than a quiet
 * omission. An unresolvable command buffer is refused too. Both are the far
 * side's bug, so both go to the error queue rather than throwing.
 *
 * @param {object} state The replayer's mutable state.
 * @param {bigint} sequence
 * @param {object} command
 */
export function submit(state, sequence, command) {
  const named = `submit (command ${sequence})`;
  if (!state.device) {
    state.errors.push(`${named} ran before any device opened`);
    return;
  }
  if (command.waits.length > 0 || command.signals.length > 0) {
    state.errors.push(
      `${named} carries ${command.waits.length} wait(s) and ${command.signals.length} ` +
        'signal(s), and WebGPU has no semaphores to satisfy them — its single queue ' +
        'is ordered and it inserts hazard barriers itself'
    );
    return;
  }
  const buffers = [];
  for (let i = 0; i < command.commandBuffers.length; i += 1) {
    const handle = command.commandBuffers[i];
    const buffer = state.commandBuffers.get(handle);
    if (buffer === undefined) {
      state.errors.push(
        `${named} names command buffer ${handle.index}.${handle.generation}, which this ` +
          'replayer holds no finished command buffer under'
      );
      return;
    }
    buffers.push(buffer);
  }
  state.device.queue.submit(buffers);
}

/**
 * Starts a readback: maps the buffer asynchronously and files the in-flight
 * request under the handle wasm allocated.
 *
 * NO REPLY — the handle came in with the command, so nothing is waiting to
 * learn it; {@link pollReadback} is what is answered. The `mapAsync`
 * is NOT awaited inside `replay`: the request is filed `'mapping'`, and when
 * the promise resolves the mapped range is copied out and the state becomes
 * `'ready'`. Copied, not viewed — `getMappedRange` returns a view that
 * `unmap`/destroy invalidates, so a poll a frame later would read a detached
 * buffer.
 *
 * REFUSALS WEBGPU CANNOT EXPRESS, each into the error queue AND onto the
 * request itself: a request before any device opened, a `Some` `after` (a
 * semaphore wait — WebGPU's `mapAsync` is exactly "everything submitted so
 * far", the `None` case, and it has no way to wait on a value), and an
 * unresolvable buffer. A `mapAsync` that rejects — a buffer destroyed before
 * it resolved, a range the browser will not map — and a `getMappedRange` that
 * throws after it resolved land there too. A DEVICE LOST MID-MAP DOES NOT:
 * it is one event for the whole replayer rather than this request's own
 * failure, so `loseDevice` (`error-scopes.js`) files it on every entry in
 * flight with the reason the loss composed, and the `AbortError` that then
 * arrives here is left alone.
 *
 * BOTH DESTINATIONS, AND THEY ANSWER DIFFERENT QUESTIONS. The error queue is
 * what `Device::take_error` drains, which tells the engine its device is
 * unwell; {@link pollReadback} is what tells the one caller waiting
 * on *these bytes* that they are never arriving. Recording only the first is
 * what used to leave a request filed `'mapping'` for ever, with
 * `poll_readback` answering `Pending` every frame to a caller that had no
 * other way to stop.
 *
 * NEITHER DESTINATION HEARS FROM A READBACK THAT WAS ABANDONED. A caller may
 * {@link destroyReadback} one whose map has not settled — the seam
 * allows it, and `crcbl-render`'s culling-statistics ring releases a slot's
 * request once per frame whether or not it settled — and the `unmap` that
 * release consists of is specified to reject the map in flight with an
 * `AbortError`. That rejection is this replayer cancelling its
 * own request, not the device reporting a fault, so the handlers below leave
 * on the flag rather than filing it; see {@link destroyReadback} for
 * why there is nothing to tell it apart from a genuine one by.
 *
 * @param {object} state The replayer's mutable state.
 * @param {bigint} sequence
 * @param {object} command
 */
export function requestReadback(state, sequence, command) {
  const named = `readback ${command.readback.index}.${command.readback.generation} (command ${sequence})`;
  if (!state.device) {
    failReadback(
      state,
      command.readback,
      `${named} was requested before any device opened`
    );
    return;
  }
  if (command.after !== null) {
    failReadback(
      state,
      command.readback,
      `${named} names an 'after' semaphore, which WebGPU has no way to wait on — ` +
        'its mapAsync observes everything submitted so far and nothing finer'
    );
    return;
  }
  const buffer = state.buffers.get(command.buffer);
  if (buffer === undefined) {
    failReadback(
      state,
      command.readback,
      `${named} reads buffer ${command.buffer.index}.${command.buffer.generation}, which this ` +
        'replayer holds no live buffer under'
    );
    return;
  }
  const offset = Number(command.offset);
  const size = Number(command.size);
  const entry = {
    buffer,
    offset,
    size,
    state: 'mapping',
    bytes: null,
    reason: null,
    abandoned: false,
  };
  state.readbacks.insert(command.readback, entry);
  state.inFlight += 1;
  buffer
    .mapAsync(GPU_MAP_READ, offset, size)
    .then(() => {
      // Resolved and then destroyed, in that order and inside one turn of the
      // event loop: the destroy has already unmapped, so there is nothing left
      // to copy out and `getMappedRange` would throw on a buffer whose mapping
      // is gone. Nobody can ask for the bytes either — the entry left the
      // table with the destroy.
      if (entry.abandoned) return;
      // The device died while this was in flight: the entry is already filed
      // `'failed'` with the loss, and a map that somehow resolved anyway is
      // reading memory a dead device owns.
      if (state.lost !== null) return;
      // A fresh copy: `getMappedRange` is a view onto memory `unmap` reclaims,
      // so the bytes have to leave it before a destroy can.
      entry.bytes = new Uint8Array(
        buffer.getMappedRange(offset, size).slice(0)
      );
      entry.state = 'ready';
    })
    .catch((error) => {
      // The `.catch` covers the `.then` above it as well as the map, which is
      // deliberate: a buffer destroyed between the two makes `getMappedRange`
      // throw, and that is the same outcome for the same request.
      //
      // Except when the request was abandoned, where the rejection is the
      // destroy's own `unmap` arriving back. Filing it made the ordinary
      // release of an outstanding readback look like a device fault, and
      // `Engine::acquire` takes any `take_error` message as a reason to stop
      // the frame loop.
      if (entry.abandoned) return;
      // AND WHEN THE DEVICE DIED, THIS REJECTION IS THE DEATH ARRIVING
      // THROUGH THIS CALL. WebGPU rejects an outstanding map with an
      // `AbortError` when the device goes, and filing that is how a lost
      // device got reported as "readback N could not be mapped: AbortError" —
      // a sentence naming a call that was fine. `loseDevice`
      // (`error-scopes.js`) has already filed this entry with the loss by
      // then, so the rejection is left alone — "by then" being the
      // specification's order for "lose the device", which resolves `lost`
      // before it completes the steps that wait on a loss, and what a real
      // browser was watched doing under a real loss. `docs/browser.md` records
      // the one ordering that does not hold.
      if (state.lost !== null) return;
      const reason = `${named} could not be mapped: ${String(error)}`;
      state.errors.push(reason);
      entry.state = 'failed';
      entry.reason = reason;
    })
    .finally(() => {
      state.inFlight -= 1;
    });
}

/**
 * Files a readback as failed before it ever reached the browser, and records
 * the reason on the error queue too.
 *
 * The entry exists so the poll has something to answer: a refusal that filed
 * nothing leaves {@link pollReadback} looking at an absent handle,
 * which is the same dead end from the caller's side.
 *
 * @param {object} state The replayer's mutable state.
 * @param {{ index: number, generation: number }} readback
 * @param {string} reason
 */
function failReadback(state, readback, reason) {
  state.errors.push(reason);
  state.readbacks.insert(readback, {
    buffer: null,
    offset: 0,
    size: 0,
    state: 'failed',
    bytes: null,
    reason,
    abandoned: false,
  });
}

/**
 * Answers where a readback has got to, on the reply channel.
 *
 * ANSWERED WITHIN THE CALL, like `surfaceCaps` (`presentation.js`): the map
 * runs on its own promise and this only reads the state it left, so deferring
 * would add a frame for nothing. A `'ready'` request answers
 * `ReplyWriter#readbackReady` with the copied bytes, a `'failed'` one
 * `ReplyWriter#readbackFailed` with the reason, and anything else
 * `ReplyWriter#readbackPending`. Every path queues exactly one reply naming
 * this command's sequence, because a poll that named nothing would leave the
 * far side waiting for ever.
 *
 * PENDING IS ONLY HONEST WHILE SOMETHING IS STILL COMING. `Pending` means "ask
 * again next frame", so answering it to a request that has settled the wrong
 * way is an instruction to poll for ever — the caller has no deadline and no
 * other channel. That is why a rejected map and a handle nothing was requested
 * under both answer `ReadbackFailed`: neither will ever produce bytes, and the
 * far side turns the reason into a `HalError::DeviceLost` the caller can act
 * on. The error queue still gets a copy, for the engine's own health check.
 *
 * @param {object} state The replayer's mutable state.
 * @param {bigint} sequence
 * @param {{ readback: { index: number, generation: number } }} command
 */
export function pollReadback(state, sequence, command) {
  const entry = state.readbacks.get(command.readback);
  if (entry === undefined) {
    const reason =
      `poll (command ${sequence}) names readback ` +
      `${command.readback.index}.${command.readback.generation}, which this replayer holds ` +
      'no in-flight readback under';
    state.errors.push(reason);
    state.replies.readbackFailed(sequence, command.readback, reason);
    state.queued = true;
    return;
  }
  if (entry.state === 'ready') {
    state.replies.readbackReady(sequence, command.readback, entry.bytes);
  } else if (entry.state === 'failed') {
    state.replies.readbackFailed(sequence, command.readback, entry.reason);
  } else {
    state.replies.readbackPending(sequence, command.readback);
  }
  state.queued = true;
}

/**
 * Releases a readback and unmaps its buffer.
 *
 * `GPUBuffer.unmap()` is the release WebGPU calls for — abandoning a readback
 * without it leaks a mapped buffer — and it is what makes destroying a readback
 * an explicit op on this seam. It does NOT destroy the buffer: the buffer has
 * its own `DestroyBuffer`.
 *
 * A DESTROY THAT NAMES NOTHING LIVE IS A NO-OP, in both of its ways — an empty
 * slot and a stale generation — because `HandleTable#remove` answers
 * `undefined` for both. A request refused before it reached the browser has no
 * buffer to unmap either: nothing was ever mapped for it.
 *
 * DESTROYING ONE WHOSE MAP HAS NOT SETTLED IS LEGAL, AND IT IS WHAT `abandoned`
 * IS FOR. `unmap()`'s first specified step is "if `this.[[pending_map]]` is not
 * null, reject `this.[[pending_map]]` with an `AbortError`", so cancelling a
 * map in flight is not a misuse of WebGPU — it *is* WebGPU's cancellation, and
 * the rejection is the acknowledgement rather than a failure. The flag is set
 * before the `unmap` so that {@link requestReadback}'s handlers, which
 * hold this same entry, can leave rather than file it. Without it a caller that
 * gave up on an outstanding readback got the cancellation back as a device
 * error, which is what `Engine::acquire` stops the frame loop over.
 *
 * NOTHING TELLS THAT REJECTION APART FROM A GENUINE ONE, which is why the flag
 * and not a check of the error. WebGPU rejects a map with an `AbortError` when
 * the device is lost too, and the specification's map-failure steps say so in
 * as many words: "this is the same error type produced by cancelling the map
 * using `unmap()`". A device lost is not told apart *here* either, and does
 * not have to be: `loseDevice` (`error-scopes.js`) has already recorded it and
 * failed this entry with the reason by the time such a rejection arrives, so
 * the handler leaves on that rather than on this flag.
 *
 * THE SETTLED STATES NEED NO BRANCH. The same steps end "if `this.[[mapping]]`
 * is null, return", so unmapping a request whose map rejected — mapped nothing,
 * holds nothing — is a no-op rather than an error, and a `'ready'` one has had
 * its bytes copied out already.
 *
 * @param {object} state The replayer's mutable state.
 * @param {{ readback: { index: number, generation: number } }} command
 */
export function destroyReadback(state, command) {
  const entry = state.readbacks.remove(command.readback);
  if (!entry?.buffer) return;
  entry.abandoned = true;
  entry.buffer.unmap();
}
