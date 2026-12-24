// Debug markers, buffer/texture copies, depth-plane copies, compressed block copies, uploads, and barriers.

import { FORMAT } from '../../engine/gpu-reply.js';
import { webgpuTextureFormatFor } from '../../engine/gpu-replay.js';
import { frameOf, handle, readyWithDevice, stubDevice } from './stubs.mjs';
import {
  check,
  checkEqual,
  storageBufferAt,
  sampledImageAt,
  encoderCommand,
  openPass,
  openedPass,
  openedComputePass,
} from './harness.mjs';

/**
 * @param {object} ctx Shared fixture commands and helpers from `gpu-replay.mjs`.
 */
export async function runTransfers(ctx) {
  const { images } = ctx;

  // ---- the debug ops: a promise the device already makes ------------------
  //
  // `CORE_FEATURES` grants `Features::DEBUG_MARKERS` unconditionally, so every
  // device this replayer opens reports it — which is only honest if the three
  // ops actually reach the browser. `pushDebugGroup`, `popDebugGroup` and
  // `insertDebugMarker` exist on the command encoder AND on both pass encoders,
  // and those are different objects with independent group stacks. So what these
  // checks pin is WHICH object each call landed on: a push that went to the
  // encoder while a pass was open is an unbalanced group, and WebGPU refuses the
  // whole `finish()` over one.
  {
    // **With no pass open the region goes on the ENCODER**, which is the scope a
    // frame-level label belongs to.
    const { replayer, device } = await readyWithDevice();
    replayer.replay(frameOf(encoderCommand, 700n));
    replayer.replay(frameOf({ name: 'BeginDebugLabel', label: 'frame' }, 701n));
    const encoder = device.createdEncoders.at(-1);
    checkEqual(
      encoder.debugGroups,
      ['frame'],
      'a BeginDebugLabel with no pass open pushes the group on the encoder'
    );
    check(
      replayer.pendingErrors === 0,
      'and a valid BeginDebugLabel leaves the error queue empty'
    );
  }
  {
    // **With a render pass open the region goes on the PASS**, not the encoder —
    // `GPURenderPassEncoder` has its own `pushDebugGroup` and its own stack.
    const { replayer, device } = await readyWithDevice();
    const pass = openedPass(replayer, device);
    replayer.replay(
      frameOf({ name: 'BeginDebugLabel', label: 'gbuffer' }, 602n)
    );
    const encoder = device.createdEncoders.at(-1);
    check(
      pass.debugGroups.length === 1 &&
        pass.debugGroups[0] === 'gbuffer' &&
        encoder.debugGroups.length === 0,
      `a BeginDebugLabel inside a render pass pushes on the pass and not the encoder (${JSON.stringify([pass.debugGroups, encoder.debugGroups])})`
    );
  }
  {
    // **With a compute pass open the region goes on the COMPUTE pass**, the
    // third of the three scopes.
    const { replayer, device } = await readyWithDevice();
    const pass = openedComputePass(replayer, device);
    replayer.replay(frameOf({ name: 'BeginDebugLabel', label: 'cull' }, 702n));
    const encoder = device.createdEncoders.at(-1);
    check(
      pass.debugGroups.length === 1 &&
        pass.debugGroups[0] === 'cull' &&
        encoder.debugGroups.length === 0,
      `a BeginDebugLabel inside a compute pass pushes on the compute pass (${JSON.stringify([pass.debugGroups, encoder.debugGroups])})`
    );
  }
  {
    // **THE POP GOES TO THE OBJECT THAT PUSHED**, not to whatever is open when it
    // arrives. A frame-level region opened on the encoder and closed after a pass
    // has opened must still pop the ENCODER — popping the pass would leave the
    // encoder's group open and unbalance the pass's stack at once.
    const { replayer, device } = await readyWithDevice();
    replayer.replay(frameOf(encoderCommand, 700n));
    replayer.replay(frameOf({ name: 'BeginDebugLabel', label: 'frame' }, 701n));
    replayer.replay(frameOf(openPass, 702n));
    replayer.replay(frameOf({ name: 'EndDebugLabel' }, 703n));
    const encoder = device.createdEncoders.at(-1);
    check(
      encoder.poppedGroups === 1 &&
        encoder.pass.poppedGroups === 0 &&
        replayer.pendingErrors === 0,
      `an EndDebugLabel pops the scope that pushed (encoder ${encoder.poppedGroups}, pass ${encoder.pass.poppedGroups})`
    );
  }
  {
    // **Nesting closes innermost first.** A frame region on the encoder, a pass
    // region on the pass: the first pop takes the pass's and the second the
    // encoder's, which is the ordering a real capture tool shows.
    const { replayer, device } = await readyWithDevice();
    replayer.replay(frameOf(encoderCommand, 700n));
    replayer.replay(frameOf({ name: 'BeginDebugLabel', label: 'frame' }, 701n));
    replayer.replay(frameOf(openPass, 702n));
    replayer.replay(
      frameOf({ name: 'BeginDebugLabel', label: 'gbuffer' }, 703n)
    );
    const encoder = device.createdEncoders.at(-1);
    replayer.replay(frameOf({ name: 'EndDebugLabel' }, 704n));
    const afterInner = [encoder.pass.poppedGroups, encoder.poppedGroups];
    replayer.replay(frameOf({ name: 'EndDebugLabel' }, 705n));
    checkEqual(
      [afterInner, [encoder.pass.poppedGroups, encoder.poppedGroups]],
      [
        [1, 0],
        [1, 1],
      ],
      'nested regions pop innermost first: the pass, then the encoder'
    );
  }
  {
    // **A pop with no region open is a malformed stream**, into the error queue
    // rather than thrown — {@link Replayer#endRenderPass}'s judgement.
    const { replayer, device } = await readyWithDevice();
    replayer.replay(frameOf(encoderCommand, 700n));
    replayer.replay(frameOf({ name: 'EndDebugLabel' }, 701n));
    const encoder = device.createdEncoders.at(-1);
    const error = replayer.takeError();
    check(
      error !== null &&
        error.includes('with none open') &&
        encoder.poppedGroups === 0,
      `an EndDebugLabel with no region open goes to the error queue and pops nothing (${JSON.stringify(error)})`
    );
  }
  {
    // **A NEW ENCODER STARTS WITH AN EMPTY STACK.** A region left open when the
    // previous encoder went away has nothing to pop — carrying the entry forward
    // would pop a finished encoder, which is a browser error a frame later.
    const { replayer, device } = await readyWithDevice();
    replayer.replay(frameOf(encoderCommand, 700n));
    replayer.replay(frameOf({ name: 'BeginDebugLabel', label: 'frame' }, 701n));
    const first = device.createdEncoders.at(-1);
    replayer.replay(frameOf(encoderCommand, 702n));
    replayer.replay(frameOf({ name: 'EndDebugLabel' }, 703n));
    const error = replayer.takeError();
    check(
      error !== null &&
        error.includes('with none open') &&
        first.poppedGroups === 0,
      `a region left open on a previous encoder is not popped on the next (${JSON.stringify(error)}, popped ${first.poppedGroups})`
    );
  }
  {
    // **A region with no encoder open at all is a mid-frame ordering fault**, the
    // judgement every recording arm makes.
    const { replayer } = await readyWithDevice();
    replayer.replay(frameOf({ name: 'BeginDebugLabel', label: 'frame' }, 701n));
    const error = replayer.takeError();
    check(
      error !== null && error.includes('no command encoder open'),
      `a BeginDebugLabel with no encoder open goes to the error queue (${JSON.stringify(error)})`
    );
  }
  {
    // **A marker lands on the open scope and opens NO region** — the whole reason
    // it is its own command rather than a flag on the region's.
    const { replayer, device } = await readyWithDevice();
    const pass = openedPass(replayer, device);
    replayer.replay(
      frameOf({ name: 'InsertDebugMarker', label: 'cull done' }, 602n)
    );
    replayer.replay(frameOf({ name: 'EndDebugLabel' }, 603n));
    const error = replayer.takeError();
    checkEqual(
      pass.debugMarkers,
      ['cull done'],
      'an InsertDebugMarker inside a render pass marks the pass'
    );
    check(
      pass.debugGroups.length === 0 &&
        error !== null &&
        error.includes('with none open'),
      `and it opens no region, so the pop after it has nothing to close (${JSON.stringify(error)})`
    );
  }
  {
    // **With no pass open the marker goes on the encoder**, the same scope
    // resolution the region takes.
    const { replayer, device } = await readyWithDevice();
    replayer.replay(frameOf(encoderCommand, 700n));
    replayer.replay(
      frameOf({ name: 'InsertDebugMarker', label: 'frame start' }, 701n)
    );
    const encoder = device.createdEncoders.at(-1);
    checkEqual(
      encoder.debugMarkers,
      ['frame start'],
      'an InsertDebugMarker with no pass open marks the encoder'
    );
  }
  {
    // **A marker with no encoder open is a mid-frame ordering fault.**
    const { replayer } = await readyWithDevice();
    replayer.replay(
      frameOf({ name: 'InsertDebugMarker', label: 'stray' }, 701n)
    );
    const error = replayer.takeError();
    check(
      error !== null && error.includes('no command encoder open'),
      `an InsertDebugMarker with no encoder open goes to the error queue (${JSON.stringify(error)})`
    );
  }
  {
    // **A buffer→buffer copy reaches the encoder with both buffers resolved and
    // the u64 offsets and size narrowed to Number.** Two buffers are built at the
    // handles the copy names, then an encoder is opened and the copy recorded.
    const { replayer, device } = await readyWithDevice();
    const srcH = handle(80, 1);
    const dstH = handle(81, 1);
    replayer.replay(frameOf(storageBufferAt(srcH), 700n));
    replayer.replay(frameOf(storageBufferAt(dstH), 701n));
    const src = replayer.buffers.get(srcH);
    const dst = replayer.buffers.get(dstH);
    replayer.replay(frameOf(encoderCommand, 702n));
    replayer.replay(
      frameOf(
        {
          name: 'CopyBufferToBuffer',
          copy: {
            src: srcH,
            srcOffset: 16n,
            dst: dstH,
            dstOffset: 32n,
            size: 64n,
          },
        },
        703n
      )
    );
    const copies = device.createdEncoders.at(-1).bufferCopies;
    check(
      copies.length === 1 &&
        copies[0].src === src &&
        copies[0].dst === dst &&
        copies[0].srcOffset === 16 &&
        copies[0].dstOffset === 32 &&
        copies[0].size === 64 &&
        replayer.pendingErrors === 0,
      'CopyBufferToBuffer records copyBufferToBuffer(src, srcOffset, dst, dstOffset, size) with resolved buffers'
    );
  }
  {
    // **An unresolvable source or destination is named on the error queue — two
    // DISTINCT messages.** The destination is built for the source case and the
    // source for the destination case, so each isolates the handle that did not
    // resolve.
    const copyOf = (src, dst) => ({
      name: 'CopyBufferToBuffer',
      copy: { src, srcOffset: 0n, dst, dstOffset: 0n, size: 4n },
    });
    const srcCase = await readyWithDevice();
    srcCase.replayer.replay(frameOf(storageBufferAt(handle(81, 1)), 700n));
    srcCase.replayer.replay(frameOf(encoderCommand, 701n));
    srcCase.replayer.replay(
      frameOf(copyOf(handle(80, 1), handle(81, 1)), 702n)
    );
    const srcError = srcCase.replayer.takeError();

    const dstCase = await readyWithDevice();
    dstCase.replayer.replay(frameOf(storageBufferAt(handle(80, 1)), 700n));
    dstCase.replayer.replay(frameOf(encoderCommand, 701n));
    dstCase.replayer.replay(
      frameOf(copyOf(handle(80, 1), handle(81, 1)), 702n)
    );
    const dstError = dstCase.replayer.takeError();
    check(
      srcError !== null &&
        srcError.includes('80.1') &&
        srcError.includes('from') &&
        dstError !== null &&
        dstError.includes('81.1') &&
        dstError.includes('into'),
      `an unresolvable copy source names it (from) and a destination names it (into), distinctly (${JSON.stringify([srcError, dstError])})`
    );
  }
  {
    // **A buffer copy with no encoder open is a mid-frame ordering fault** — the
    // error queue, not a throw, and refused before either buffer is resolved.
    const { replayer } = await readyWithDevice();
    replayer.replay(
      frameOf(
        {
          name: 'CopyBufferToBuffer',
          copy: {
            src: handle(80, 1),
            srcOffset: 0n,
            dst: handle(81, 1),
            dstOffset: 0n,
            size: 4n,
          },
        },
        702n
      )
    );
    const error = replayer.takeError();
    check(
      error !== null && error.includes('no command encoder open'),
      `a buffer copy with no encoder goes to the error queue (${JSON.stringify(error)})`
    );
  }

  // ---- the remaining copies and the buffer fill ----------------------------
  //
  // `CopyBufferToImage` and `CopyImageToImage` record onto the encoder itself
  // (spied by `bufferToImageCopies` / `imageCopies`), and `ClearBuffer` maps to
  // `clearBuffer` (spied by `bufferFills`). It refused a non-zero value until
  // the seam's fill became a clear and there was nothing left to refuse. None
  // answers a reply, so a malformed one leaves a line on the device's error
  // queue instead of throwing.
  {
    // **A buffer→image copy reaches the encoder with buffer and image resolved,
    // the texel pitch turned into bytesPerRow, and the arguments in
    // copyBufferToTexture's order (source = buffer layout, destination =
    // texture) — the reverse of copyTextureToBuffer.** `bufferRowLength` is 0
    // here, so the row is the copy width (4 texels × 4 bytes = 16).
    const { replayer, device } = await readyWithDevice();
    const bufH = handle(80, 1);
    const imgH = handle(90, 1);
    replayer.replay(frameOf(storageBufferAt(bufH), 700n));
    replayer.replay(frameOf(sampledImageAt(imgH), 701n));
    const buffer = replayer.buffers.get(bufH);
    const image = replayer.images.get(imgH);
    replayer.replay(frameOf(encoderCommand, 702n));
    replayer.replay(
      frameOf(
        {
          name: 'CopyBufferToImage',
          buffer: bufH,
          bufferOffset: 8n,
          bufferRowLength: 0,
          bufferImageHeight: 0,
          image: imgH,
          imageSubresource: {
            aspect: ['COLOR'],
            mip: 0,
            baseLayer: 0,
            layerCount: 1,
          },
          imageOffset: { x: 2, y: 3, z: 0 },
          imageExtent: { width: 4, height: 4, depthOrLayers: 1 },
        },
        703n
      )
    );
    const copies = device.createdEncoders.at(-1).bufferToImageCopies;
    check(
      copies.length === 1 &&
        copies[0].source.buffer === buffer &&
        copies[0].source.offset === 8 &&
        copies[0].source.bytesPerRow === 16 &&
        copies[0].destination.texture === image &&
        copies[0].destination.origin.x === 2 &&
        copies[0].destination.origin.y === 3 &&
        copies[0].size.width === 4 &&
        copies[0].size.height === 4 &&
        replayer.pendingErrors === 0,
      'CopyBufferToImage records copyBufferToTexture(bufferLayout, textureView, size) with resolved handles'
    );
  }
  {
    // **THE ARRAY LAYER IS `origin.z`, AND IT ARRIVES IN THE SUBRESOURCE.** The
    // seam names a copy's layer in `image_subresource.base_layer` — Vulkan's
    // spelling — and leaves `image_offset.z` for a 3D image's depth, while
    // WebGPU has one `z` carrying both. Dropping the layer is silent: every
    // layer of an array page lands on layer 0, the last copy wins, and the page
    // reads back as its final layer everywhere with no validation message. So
    // the base layer here is 3 and the offset's `z` is 1, and the assertion is
    // on their SUM — a mapping that used either one alone passes half of it.
    const { replayer, device } = await readyWithDevice();
    const bufH = handle(80, 1);
    const imgH = handle(90, 1);
    replayer.replay(frameOf(storageBufferAt(bufH), 700n));
    replayer.replay(frameOf(sampledImageAt(imgH), 701n));
    const image = replayer.images.get(imgH);
    replayer.replay(frameOf(encoderCommand, 702n));
    replayer.replay(
      frameOf(
        {
          name: 'CopyBufferToImage',
          buffer: bufH,
          bufferOffset: 0n,
          bufferRowLength: 0,
          bufferImageHeight: 0,
          image: imgH,
          imageSubresource: {
            aspect: ['COLOR'],
            mip: 0,
            baseLayer: 3,
            layerCount: 1,
          },
          imageOffset: { x: 0, y: 0, z: 1 },
          imageExtent: { width: 4, height: 4, depthOrLayers: 1 },
        },
        703n
      )
    );
    const copies = device.createdEncoders.at(-1).bufferToImageCopies;
    check(
      copies.length === 1 &&
        copies[0].destination.texture === image &&
        copies[0].destination.origin.z === 4 &&
        replayer.pendingErrors === 0,
      `CopyBufferToImage puts image_subresource.base_layer + image_offset.z in origin.z (${JSON.stringify(
        copies.at(-1)?.destination?.origin ?? null
      )})`
    );
  }
  {
    // **An unresolvable source buffer or destination image is named on the error
    // queue — two DISTINCT messages.** The image is built for the buffer case and
    // the buffer for the image case, so each isolates the handle that did not
    // resolve.
    const copyOf = (buffer, image) => ({
      name: 'CopyBufferToImage',
      buffer,
      bufferOffset: 0n,
      bufferRowLength: 0,
      bufferImageHeight: 0,
      image,
      imageSubresource: {
        aspect: ['COLOR'],
        mip: 0,
        baseLayer: 0,
        layerCount: 1,
      },
      imageOffset: { x: 0, y: 0, z: 0 },
      imageExtent: { width: 4, height: 4, depthOrLayers: 1 },
    });
    const bufCase = await readyWithDevice();
    bufCase.replayer.replay(frameOf(sampledImageAt(handle(90, 1)), 700n));
    bufCase.replayer.replay(frameOf(encoderCommand, 701n));
    bufCase.replayer.replay(
      frameOf(copyOf(handle(80, 1), handle(90, 1)), 702n)
    );
    const bufError = bufCase.replayer.takeError();

    const imgCase = await readyWithDevice();
    imgCase.replayer.replay(frameOf(storageBufferAt(handle(80, 1)), 700n));
    imgCase.replayer.replay(frameOf(encoderCommand, 701n));
    imgCase.replayer.replay(
      frameOf(copyOf(handle(80, 1), handle(90, 1)), 702n)
    );
    const imgError = imgCase.replayer.takeError();
    check(
      bufError !== null &&
        bufError.includes('80.1') &&
        bufError.includes('from buffer') &&
        imgError !== null &&
        imgError.includes('90.1') &&
        imgError.includes('image'),
      `an unresolvable buffer→image source names the buffer and destination names the image, distinctly (${JSON.stringify([bufError, imgError])})`
    );
  }
  {
    // **A buffer→image copy with no encoder open is a mid-frame ordering fault.**
    const { replayer } = await readyWithDevice();
    replayer.replay(
      frameOf(
        {
          name: 'CopyBufferToImage',
          buffer: handle(80, 1),
          bufferOffset: 0n,
          bufferRowLength: 0,
          bufferImageHeight: 0,
          image: handle(90, 1),
          imageSubresource: {
            aspect: ['COLOR'],
            mip: 0,
            baseLayer: 0,
            layerCount: 1,
          },
          imageOffset: { x: 0, y: 0, z: 0 },
          imageExtent: { width: 4, height: 4, depthOrLayers: 1 },
        },
        702n
      )
    );
    const error = replayer.takeError();
    check(
      error !== null && error.includes('no command encoder open'),
      `a buffer→image copy with no encoder goes to the error queue (${JSON.stringify(error)})`
    );
  }

  // ---- the depth plane, in both directions ---------------------------------
  //
  // A shadow atlas is read back through this, and a depth image is not a colour
  // image of a different width: the bytes-per-texel is per PLANE, the aspect has
  // to name one plane rather than `'all'`, and WebGPU permits each plane in each
  // DIRECTION separately. `depth32float` reads back and cannot be written from a
  // buffer; `depth16unorm` does both; `depth24plus-stencil8`'s depth plane does
  // neither. Each of those four rows is driven below, because a table that got
  // one of them wrong would still make the shadow readback work and would make
  // some other copy write the wrong bytes or refuse a legal one.
  /**
   * @param {{ index: number, generation: number }} h
   * @param {string} format A `crcbl_hal::Format` name.
   */
  const depthImageAt = (h, format) => ({
    name: 'CreateImage',
    image: h,
    label: null,
    imageType: 'D2',
    extent: { width: 4, height: 4, depthOrLayers: 1 },
    format,
    mipLevels: 1,
    samples: 1,
    usage: ['DEPTH_STENCIL_ATTACHMENT', 'TRANSFER_SRC', 'TRANSFER_DST'],
  });
  /**
   * A copy of one plane of the image at `imgH`, in whichever direction `name`
   * names. Tightly packed, so `bytesPerRow` is the copy width times the plane's
   * own footprint — 4 texels wide, which is what the checks multiply.
   *
   * @param {string} name `'CopyImageToBuffer'` or `'CopyBufferToImage'`.
   * @param {{ index: number, generation: number }} bufH
   * @param {{ index: number, generation: number }} imgH
   * @param {string[]} aspect `crcbl_hal::ImageAspect` flag names.
   */
  const planeCopy = (name, bufH, imgH, aspect) => ({
    name,
    buffer: bufH,
    bufferOffset: 0n,
    bufferRowLength: 0,
    bufferImageHeight: 0,
    image: imgH,
    imageSubresource: { aspect, mip: 0, baseLayer: 0, layerCount: 1 },
    imageOffset: { x: 0, y: 0, z: 0 },
    imageExtent: { width: 4, height: 4, depthOrLayers: 1 },
  });
  /**
   * Replays a device, a buffer, a depth image of `format` and an encoder, then
   * the plane copy, and hands back what the encoder recorded and what landed on
   * the error queue.
   *
   * `depth32float-stencil8` is a `GPUFeatureName` as well as a format, so the
   * device this opens holds it — a device without it refuses the image itself
   * and every check past that point would be asserting about a handle nothing
   * created.
   *
   * @param {string} name `'CopyImageToBuffer'` or `'CopyBufferToImage'`.
   * @param {string} format A `crcbl_hal::Format` name.
   * @param {string[]} aspect `crcbl_hal::ImageAspect` flag names.
   */
  const depthCopyCase = async (name, format, aspect) => {
    const bufH = handle(80, 1);
    const imgH = handle(90, 1);
    const { replayer, device } = await readyWithDevice({
      device: stubDevice(['depth32float-stencil8']),
    });
    replayer.replay(frameOf(storageBufferAt(bufH), 700n));
    replayer.replay(frameOf(depthImageAt(imgH, format), 701n));
    replayer.replay(frameOf(encoderCommand, 702n));
    replayer.replay(frameOf(planeCopy(name, bufH, imgH, aspect), 703n));
    const encoder = device.createdEncoders.at(-1);
    return {
      recorded:
        name === 'CopyImageToBuffer'
          ? encoder.imageToBufferCopies
          : encoder.bufferToImageCopies,
      error: replayer.takeError(),
      image: replayer.images.get(imgH),
    };
  };
  {
    // **THE SHADOW READBACK: `depth32float` copies out, with the depth aspect on
    // the texture side and four bytes a texel.** Passing no aspect at all would
    // leave WebGPU's `'all'` default, which it rejects for a depth-stencil
    // format — so the assertion is on the aspect as much as on the pitch.
    const { recorded, error, image } = await depthCopyCase(
      'CopyImageToBuffer',
      'D32_FLOAT',
      ['DEPTH']
    );
    check(
      error === null &&
        recorded.length === 1 &&
        recorded[0].source.texture === image &&
        recorded[0].source.aspect === 'depth-only' &&
        recorded[0].destination.bytesPerRow === 4 * 4 &&
        recorded[0].size.width === 4,
      `a depth32float image→buffer copy records copyTextureToBuffer with the depth aspect and a 4-byte texel (${JSON.stringify([error, recorded.map((copy) => [copy.source.aspect, copy.destination.bytesPerRow])])})`
    );
  }
  {
    // **AND `depth16unorm` IS TWO BYTES, NOT FOUR.** One table entry per format
    // and not one number for "depth": a footprint copied from the neighbouring
    // row reads every row of the image from the wrong offset, and the copy still
    // succeeds.
    const { recorded, error } = await depthCopyCase(
      'CopyImageToBuffer',
      'D16_UNORM',
      ['DEPTH']
    );
    check(
      error === null &&
        recorded.length === 1 &&
        recorded[0].destination.bytesPerRow === 4 * 2,
      `a depth16unorm image→buffer copy uses a 2-byte texel (${JSON.stringify([error, recorded.map((copy) => copy.destination.bytesPerRow)])})`
    );
  }
  {
    // **`depth16unorm` IS THE ONE DEPTH PLANE WEBGPU ALSO WRITES**, so the
    // upload direction is not refused wholesale.
    const { recorded, error, image } = await depthCopyCase(
      'CopyBufferToImage',
      'D16_UNORM',
      ['DEPTH']
    );
    check(
      error === null &&
        recorded.length === 1 &&
        recorded[0].destination.texture === image &&
        recorded[0].destination.aspect === 'depth-only' &&
        recorded[0].source.bytesPerRow === 4 * 2,
      `a depth16unorm buffer→image copy records copyBufferToTexture with the depth aspect (${JSON.stringify([error, recorded.map((copy) => [copy.destination.aspect, copy.source.bytesPerRow])])})`
    );
  }
  {
    // **THE DIRECTION IS PART OF THE RULE.** The same `depth32float` plane that
    // reads back above cannot be written from a buffer, and the refusal says so
    // rather than recording a copy the device would reject asynchronously with
    // no sequence number attached to it.
    const { recorded, error } = await depthCopyCase(
      'CopyBufferToImage',
      'D32_FLOAT',
      ['DEPTH']
    );
    check(
      recorded.length === 0 &&
        error !== null &&
        error.includes('depth32float') &&
        error.includes('destination'),
      `a depth32float buffer→image copy is refused naming the direction (${JSON.stringify(error)})`
    );
  }
  {
    // **`depth24plus-stencil8`'s DEPTH PLANE COPIES IN NEITHER DIRECTION**, and
    // the readback is the direction that would otherwise look safe.
    const { recorded, error } = await depthCopyCase(
      'CopyImageToBuffer',
      'D24_UNORM_S8_UINT',
      ['DEPTH']
    );
    check(
      recorded.length === 0 &&
        error !== null &&
        error.includes('depth24plus-stencil8') &&
        error.includes('depth-only'),
      `a depth24plus-stencil8 depth readback is refused naming the format and the plane (${JSON.stringify(error)})`
    );
  }
  {
    // **A COPY NAMES ONE PLANE.** `ImageAspect::DEPTH | ImageAspect::STENCIL` is
    // the whole image and maps to `'all'`, which is legal on a view and illegal
    // on a buffer↔texture copy of a depth-stencil format.
    const { recorded, error } = await depthCopyCase(
      'CopyImageToBuffer',
      'D32_FLOAT_S8_UINT',
      ['DEPTH', 'STENCIL']
    );
    check(
      recorded.length === 0 &&
        error !== null &&
        error.includes("'all'") &&
        error.includes('one plane'),
      `a both-planes depth-stencil copy is refused (${JSON.stringify(error)})`
    );
  }
  {
    // **THE STENCIL PLANE IS ONE BYTE AND COPIES BOTH WAYS**, on the format
    // whose depth plane copies only one way — which is what keeps the two planes
    // separate entries rather than one answer per format.
    const { recorded, error } = await depthCopyCase(
      'CopyBufferToImage',
      'D32_FLOAT_S8_UINT',
      ['STENCIL']
    );
    check(
      error === null &&
        recorded.length === 1 &&
        recorded[0].destination.aspect === 'stencil-only' &&
        recorded[0].source.bytesPerRow === 4 * 1,
      `a depth32float-stencil8 stencil upload records a 1-byte texel (${JSON.stringify([error, recorded.map((copy) => [copy.destination.aspect, copy.source.bytesPerRow])])})`
    );
  }
  {
    // **A COLOUR COPY STILL SAYS `'all'`.** The aspect is now always spelled, and
    // `'all'` is the only one a single-plane colour format accepts — so this is
    // the check that the depth work did not change what a colour readback sends.
    const { replayer, device } = await readyWithDevice();
    const bufH = handle(80, 1);
    const imgH = handle(90, 1);
    replayer.replay(frameOf(storageBufferAt(bufH), 700n));
    replayer.replay(frameOf(sampledImageAt(imgH), 701n));
    replayer.replay(frameOf(encoderCommand, 702n));
    replayer.replay(
      frameOf(planeCopy('CopyImageToBuffer', bufH, imgH, ['COLOR']), 703n)
    );
    const copies = device.createdEncoders.at(-1).imageToBufferCopies;
    check(
      replayer.pendingErrors === 0 &&
        copies.length === 1 &&
        copies[0].source.aspect === 'all' &&
        copies[0].destination.bytesPerRow === 4 * 4,
      `an rgba8unorm image→buffer copy carries the 'all' aspect and a 4-byte texel (${JSON.stringify(copies.map((copy) => copy.source.aspect))})`
    );
  }

  // ---- the compressed formats, whose rows are rows of BLOCKS ---------------
  //
  // **A BC TEXTURE'S BUFFER ROW IS A ROW OF BLOCKS, AND NOTHING REFUSES THE
  // OTHER ANSWER.** WebGPU's `GPUTexelCopyBufferLayout` strides between block
  // rows and counts block rows, while the seam — mirroring Vulkan — states both
  // pitches in texels, so a BC1 copy eight texels wide is two blocks wide and
  // its row is 16 bytes where the same arithmetic done per texel gives 64. Both
  // are legal-looking `GPUSize32`s and the copy is recorded either way: what a
  // texel-wise pitch buys is every row of the image read from the wrong offset,
  // with no validation message and nothing to attribute it to. So the extents
  // below are wider and taller than one block, which is what keeps the two
  // formulas from agreeing by accident.
  //
  // AND THE COPY `size` STAYS IN TEXELS, which is the same trap in the opposite
  // direction and is asserted beside the pitch: dividing it too would shrink
  // every BC copy to a quarter of the region it names.
  /**
   * A BC image at `h`, larger than one block in both directions.
   *
   * `TRANSFER_SRC | TRANSFER_DST` so the same image serves either direction, and
   * `SAMPLED` because a compressed texture is one nothing renders to.
   *
   * @param {{ index: number, generation: number }} h
   * @param {string} format A `crcbl_hal::Format` name.
   */
  const blockImageAt = (h, format, mipLevels = 1) => ({
    name: 'CreateImage',
    image: h,
    label: null,
    imageType: 'D2',
    extent: { width: 8, height: 8, depthOrLayers: 1 },
    format,
    mipLevels,
    samples: 1,
    usage: ['SAMPLED', 'TRANSFER_SRC', 'TRANSFER_DST'],
  });
  /**
   * Replays a buffer, an image of `format` and an encoder on a device that
   * enabled every gated format, then one copy of the whole 8×8 image in
   * whichever direction `name` names.
   *
   * The device holds `texture-compression-bc` because a BC image is refused at
   * creation without it, and a refusal there would leave every assertion past it
   * talking about a handle nothing created — `image` comes back so a check can
   * say the copy had a texture to resolve.
   *
   * `bufferRowLength` and `bufferImageHeight` default to `0`, the seam's
   * "tightly packed", and are in TEXELS when they are not.
   *
   * `mip` selects the level the copy names and `mipLevels` how many the image
   * declares, which is the only way to reach an extent a block does not divide:
   * WebGPU refuses to create a compressed texture whose size is not a whole
   * number of blocks, so a partial block exists only where halving produced one.
   *
   * @param {string} name `'CopyImageToBuffer'` or `'CopyBufferToImage'`.
   * @param {string} format A `crcbl_hal::Format` name.
   * @param {{ bufferRowLength?: number, bufferImageHeight?: number,
   *   features?: string[], mip?: number, mipLevels?: number,
   *   extent?: { width: number, height: number } }} [pitch]
   */
  const blockCopyCase = async (
    name,
    format,
    {
      bufferRowLength = 0,
      bufferImageHeight = 0,
      features = ['texture-compression-bc'],
      mip = 0,
      mipLevels = 1,
      extent = { width: 8, height: 8 },
    } = {}
  ) => {
    const bufH = handle(80, 1);
    const imgH = handle(90, 1);
    const { replayer, device } = await readyWithDevice({
      device: stubDevice(features),
    });
    replayer.replay(frameOf(storageBufferAt(bufH), 700n));
    replayer.replay(frameOf(blockImageAt(imgH, format, mipLevels), 701n));
    replayer.replay(frameOf(encoderCommand, 702n));
    replayer.replay(
      frameOf(
        {
          name,
          buffer: bufH,
          bufferOffset: 0n,
          bufferRowLength,
          bufferImageHeight,
          image: imgH,
          imageSubresource: {
            aspect: ['COLOR'],
            mip,
            baseLayer: 0,
            layerCount: 1,
          },
          imageOffset: { x: 0, y: 0, z: 0 },
          imageExtent: { ...extent, depthOrLayers: 1 },
        },
        703n
      )
    );
    const encoder = device.createdEncoders.at(-1);
    return {
      recorded:
        name === 'CopyImageToBuffer'
          ? encoder.imageToBufferCopies
          : encoder.bufferToImageCopies,
      error: replayer.takeError(),
      image: replayer.images.get(imgH),
    };
  };
  {
    // **THE UPLOAD: a BC1 block is 8 bytes and 4×4 texels**, so 8 texels of row
    // are 2 blocks and 16 bytes, and 8 texels of height are 2 block rows. A
    // per-texel pitch would say 64 and 8 — every number here differs between the
    // two formulas, and the extent, which is not converted at all, is the one
    // that must not.
    const { recorded, error, image } = await blockCopyCase(
      'CopyBufferToImage',
      'BC1_RGBA_UNORM'
    );
    check(
      error === null &&
        recorded.length === 1 &&
        recorded[0].destination.texture === image &&
        recorded[0].source.bytesPerRow === 2 * 8 &&
        recorded[0].source.rowsPerImage === 2 &&
        recorded[0].size.width === 8 &&
        recorded[0].size.height === 8,
      `a bc1-rgba-unorm buffer→image copy strides by the block row and keeps the extent in texels (${JSON.stringify(
        [
          error,
          recorded.map((copy) => [
            copy.source.bytesPerRow,
            copy.source.rowsPerImage,
            copy.size.width,
          ]),
        ]
      )})`
    );
  }
  {
    // **AND THE READBACK, which is the direction a compressed texture is
    // actually read through** — a BC page is uploaded once and read back to be
    // compared. The layout member moves to the copy's `destination` here and the
    // texture to its `source`, so a mapping that converted only one direction is
    // visible.
    const { recorded, error, image } = await blockCopyCase(
      'CopyImageToBuffer',
      'BC1_RGBA_UNORM'
    );
    check(
      error === null &&
        recorded.length === 1 &&
        recorded[0].source.texture === image &&
        recorded[0].destination.bytesPerRow === 2 * 8 &&
        recorded[0].destination.rowsPerImage === 2 &&
        recorded[0].size.width === 8,
      `a bc1-rgba-unorm image→buffer copy strides by the block row (${JSON.stringify(
        [
          error,
          recorded.map((copy) => [
            copy.destination.bytesPerRow,
            copy.destination.rowsPerImage,
          ]),
        ]
      )})`
    );
  }
  {
    // **AN EXPLICIT PITCH IS IN TEXELS TOO, and is the case a tightly packed
    // copy cannot tell apart.** `buffer_row_length` and `buffer_image_height`
    // are the caller's own numbers rather than the copy extent, so they take the
    // same division — 16 texels of row are 4 blocks and 32 bytes, and 12 texels
    // of height are 3 block rows. Neither matches the tightly packed answer
    // above nor the texel counts they arrive as.
    const { recorded, error } = await blockCopyCase(
      'CopyBufferToImage',
      'BC1_RGBA_UNORM',
      { bufferRowLength: 16, bufferImageHeight: 12 }
    );
    check(
      error === null &&
        recorded.length === 1 &&
        recorded[0].source.bytesPerRow === 4 * 8 &&
        recorded[0].source.rowsPerImage === 3,
      `an explicit buffer_row_length on a BC format converts through the block extent (${JSON.stringify(
        [
          error,
          recorded.map((copy) => [
            copy.source.bytesPerRow,
            copy.source.rowsPerImage,
          ]),
        ]
      )})`
    );
  }
  {
    // **A PARTIAL BLOCK STILL OCCUPIES A WHOLE ONE, which is the case rounding
    // down gets wrong and every block-aligned copy above agrees with it on.**
    // Mip 1 of an 8×8 BC1 image is 2×2 texels — half a block each way — and
    // WebGPU permits a copy naming a mip level's own size even when a block does
    // not divide it. Its row is one whole 8-byte block and its image one whole
    // block row; truncating the division would hand WebGPU a zero pitch, which
    // is a layout no buffer has. Reaching it needs a mip because a compressed
    // texture cannot be *created* at a size a block does not divide.
    const { recorded, error } = await blockCopyCase(
      'CopyBufferToImage',
      'BC1_RGBA_UNORM',
      { mip: 1, mipLevels: 2, extent: { width: 2, height: 2 } }
    );
    check(
      error === null &&
        recorded.length === 1 &&
        recorded[0].source.bytesPerRow === 8 &&
        recorded[0].source.rowsPerImage === 1 &&
        recorded[0].destination.mipLevel === 1 &&
        recorded[0].size.width === 2 &&
        recorded[0].size.height === 2,
      `a copy of a mip level a block does not divide rounds up to the whole block (${JSON.stringify(
        [
          error,
          recorded.map((copy) => [
            copy.source.bytesPerRow,
            copy.source.rowsPerImage,
            copy.destination.mipLevel,
            copy.size.width,
          ]),
        ]
      )})`
    );
  }
  {
    // **EVERY FORMAT THIS BACKEND CAN CREATE MUST HAVE A COPY FOOTPRINT**, and
    // the list is not written out here: it is the formats
    // {@link webgpuTextureFormatFor} answers a `GPUTextureFormat` for, asked
    // about `gpu-reply.js`'s wire table — a different module from the one under
    // question, and the whole of `crcbl_hal::Format`. A format added to
    // `TEXTURE_FORMAT` and forgotten in the footprint table therefore fails
    // here, on the run that adds it, rather than at whichever caller first
    // copies one.
    //
    // WHAT IS DRIVEN IS A COPY, NOT A TABLE LOOKUP. Each format gets an image
    // and a real `CopyImageToBuffer`, and what the check reads is that no
    // refusal named a missing footprint. A depth format refuses this copy for a
    // different reason — its `'all'` aspect names both planes — and that is the
    // right answer for it, so only the footprint refusal counts. The image being
    // created is asserted alongside: a copy whose image never resolved is
    // refused before the footprint is ever consulted, which would pass this
    // vacuously for every row.
    const gatedFeatures = ['texture-compression-bc', 'depth32float-stencil8'];
    const produced = Object.keys(FORMAT).filter(
      (format) =>
        webgpuTextureFormatFor(format, new Set(gatedFeatures)).name !== null
    );
    // A walk over an empty list passes whatever the table says, so its length is
    // its own check.
    check(
      produced.length > 0,
      `TEXTURE_FORMAT has rows to hold to the copy path (${produced.length}: ${produced.join(', ')})`
    );
    /** @type {string[]} */
    const footprintless = [];
    /** @type {string[]} */
    const uncreated = [];
    for (const format of produced) {
      const { error, image } = await blockCopyCase(
        'CopyImageToBuffer',
        format,
        { features: gatedFeatures }
      );
      if (image === undefined) uncreated.push(format);
      if (error !== null && error.includes('no block footprint')) {
        footprintless.push(format);
      }
    }
    check(
      footprintless.length === 0 && uncreated.length === 0,
      `every format TEXTURE_FORMAT produces has a copy footprint (${produced.length} driven, missing: ${
        footprintless.join(', ') || 'none'
      }; uncreated: ${uncreated.join(', ') || 'none'})`
    );
  }

  {
    // **An image→image copy reaches the encoder with both images resolved and the
    // two sides' mip levels, origins and the shared extent passed through.** The
    // two sides differ in mip and origin so a source/destination transposition is
    // visible.
    const { replayer, device } = await readyWithDevice();
    const srcH = handle(90, 1);
    const dstH = handle(91, 1);
    replayer.replay(frameOf(sampledImageAt(srcH), 700n));
    replayer.replay(frameOf(sampledImageAt(dstH), 701n));
    const src = replayer.images.get(srcH);
    const dst = replayer.images.get(dstH);
    replayer.replay(frameOf(encoderCommand, 702n));
    replayer.replay(
      frameOf(
        {
          name: 'CopyImageToImage',
          copy: {
            src: srcH,
            srcSubresource: {
              aspect: ['COLOR'],
              mip: 0,
              baseLayer: 0,
              layerCount: 1,
            },
            srcOffset: { x: 1, y: 2, z: 0 },
            dst: dstH,
            dstSubresource: {
              aspect: ['COLOR'],
              mip: 0,
              baseLayer: 0,
              layerCount: 1,
            },
            dstOffset: { x: 3, y: 4, z: 0 },
            extent: { width: 2, height: 2, depthOrLayers: 1 },
          },
        },
        703n
      )
    );
    const copies = device.createdEncoders.at(-1).imageCopies;
    check(
      copies.length === 1 &&
        copies[0].source.texture === src &&
        copies[0].source.origin.x === 1 &&
        copies[0].source.origin.y === 2 &&
        copies[0].destination.texture === dst &&
        copies[0].destination.origin.x === 3 &&
        copies[0].destination.origin.y === 4 &&
        copies[0].size.width === 2 &&
        copies[0].size.height === 2 &&
        replayer.pendingErrors === 0,
      'CopyImageToImage records copyTextureToTexture(src, dst, extent) with resolved images'
    );
  }
  {
    // The same layer statement `CopyBufferToImage` makes above, on the copy with
    // a subresource on BOTH sides: each origin's `z` is that side's own
    // `base_layer` plus its own offset, so a mapping that read one side's layer
    // for both — or added the layers to the wrong offsets — is visible. The four
    // numbers are distinct and no two sum alike.
    const { replayer, device } = await readyWithDevice();
    const srcH = handle(90, 1);
    const dstH = handle(91, 1);
    replayer.replay(frameOf(sampledImageAt(srcH), 700n));
    replayer.replay(frameOf(sampledImageAt(dstH), 701n));
    replayer.replay(frameOf(encoderCommand, 702n));
    replayer.replay(
      frameOf(
        {
          name: 'CopyImageToImage',
          copy: {
            src: srcH,
            srcSubresource: {
              aspect: ['COLOR'],
              mip: 0,
              baseLayer: 1,
              layerCount: 1,
            },
            srcOffset: { x: 0, y: 0, z: 2 },
            dst: dstH,
            dstSubresource: {
              aspect: ['COLOR'],
              mip: 0,
              baseLayer: 4,
              layerCount: 1,
            },
            dstOffset: { x: 0, y: 0, z: 8 },
            extent: { width: 2, height: 2, depthOrLayers: 1 },
          },
        },
        703n
      )
    );
    const copies = device.createdEncoders.at(-1).imageCopies;
    check(
      copies.length === 1 &&
        copies[0].source.origin.z === 3 &&
        copies[0].destination.origin.z === 12 &&
        replayer.pendingErrors === 0,
      `CopyImageToImage puts each side's own base_layer + offset.z in its origin.z (${JSON.stringify(
        [
          copies.at(-1)?.source?.origin?.z ?? null,
          copies.at(-1)?.destination?.origin?.z ?? null,
        ]
      )})`
    );
  }
  {
    // **An unresolvable source or destination image is named on the error queue —
    // two DISTINCT messages.**
    const copyOf = (src, dst) => ({
      name: 'CopyImageToImage',
      copy: {
        src,
        srcSubresource: {
          aspect: ['COLOR'],
          mip: 0,
          baseLayer: 0,
          layerCount: 1,
        },
        srcOffset: { x: 0, y: 0, z: 0 },
        dst,
        dstSubresource: {
          aspect: ['COLOR'],
          mip: 0,
          baseLayer: 0,
          layerCount: 1,
        },
        dstOffset: { x: 0, y: 0, z: 0 },
        extent: { width: 2, height: 2, depthOrLayers: 1 },
      },
    });
    const srcCase = await readyWithDevice();
    srcCase.replayer.replay(frameOf(sampledImageAt(handle(91, 1)), 700n));
    srcCase.replayer.replay(frameOf(encoderCommand, 701n));
    srcCase.replayer.replay(
      frameOf(copyOf(handle(90, 1), handle(91, 1)), 702n)
    );
    const srcError = srcCase.replayer.takeError();

    const dstCase = await readyWithDevice();
    dstCase.replayer.replay(frameOf(sampledImageAt(handle(90, 1)), 700n));
    dstCase.replayer.replay(frameOf(encoderCommand, 701n));
    dstCase.replayer.replay(
      frameOf(copyOf(handle(90, 1), handle(91, 1)), 702n)
    );
    const dstError = dstCase.replayer.takeError();
    check(
      srcError !== null &&
        srcError.includes('90.1') &&
        srcError.includes('from') &&
        dstError !== null &&
        dstError.includes('91.1') &&
        dstError.includes('into'),
      `an unresolvable image copy source names it (from) and a destination names it (into), distinctly (${JSON.stringify([srcError, dstError])})`
    );
  }
  {
    // **An image→image copy with no encoder open is a mid-frame ordering fault.**
    const { replayer } = await readyWithDevice();
    replayer.replay(
      frameOf(
        {
          name: 'CopyImageToImage',
          copy: {
            src: handle(90, 1),
            srcSubresource: {
              aspect: ['COLOR'],
              mip: 0,
              baseLayer: 0,
              layerCount: 1,
            },
            srcOffset: { x: 0, y: 0, z: 0 },
            dst: handle(91, 1),
            dstSubresource: {
              aspect: ['COLOR'],
              mip: 0,
              baseLayer: 0,
              layerCount: 1,
            },
            dstOffset: { x: 0, y: 0, z: 0 },
            extent: { width: 2, height: 2, depthOrLayers: 1 },
          },
        },
        702n
      )
    );
    const error = replayer.takeError();
    check(
      error !== null && error.includes('no command encoder open'),
      `an image→image copy with no encoder goes to the error queue (${JSON.stringify(error)})`
    );
  }
  {
    // **A zero fill maps to clearBuffer(buffer, offset, size) with the buffer
    // resolved and the u64 offset and size narrowed to Number.**
    const { replayer, device } = await readyWithDevice();
    const bufH = handle(80, 1);
    replayer.replay(frameOf(storageBufferAt(bufH), 700n));
    const buffer = replayer.buffers.get(bufH);
    replayer.replay(frameOf(encoderCommand, 701n));
    replayer.replay(
      frameOf(
        { name: 'ClearBuffer', buffer: bufH, offset: 16n, size: 64n },
        702n
      )
    );
    const fills = device.createdEncoders.at(-1).bufferFills;
    check(
      fills.length === 1 &&
        fills[0].buffer === buffer &&
        fills[0].offset === 16 &&
        fills[0].size === 64 &&
        replayer.pendingErrors === 0,
      'ClearBuffer records clearBuffer(buffer, offset, size) with the buffer resolved'
    );
  }
  {
    // **A clear with no encoder open is a mid-frame ordering fault.**
    const { replayer } = await readyWithDevice();
    replayer.replay(
      frameOf(
        { name: 'ClearBuffer', buffer: handle(80, 1), offset: 0n, size: 4n },
        702n
      )
    );
    const error = replayer.takeError();
    check(
      error !== null && error.includes('no command encoder open'),
      `a clear with no encoder goes to the error queue (${JSON.stringify(error)})`
    );
  }
  {
    // **A clear of an unresolvable buffer is named on the error queue.** The
    // encoder is open, so the refusal is the buffer's.
    const { replayer } = await readyWithDevice();
    replayer.replay(frameOf(encoderCommand, 701n));
    replayer.replay(
      frameOf(
        { name: 'ClearBuffer', buffer: handle(80, 1), offset: 0n, size: 4n },
        702n
      )
    );
    const error = replayer.takeError();
    check(
      error !== null && error.includes('80.1'),
      `a clear of an unresolvable buffer names it on the error queue (${JSON.stringify(error)})`
    );
  }

  // ---- the host→buffer upload: queue.writeBuffer ---------------------------
  //
  // `WriteBuffer` is a `Device` method, NOT an encoder one — it submits through
  // `queue.writeBuffer` (spied by `bufferWrites`) with no encoder open, between
  // frames. Its refusals are a write before any device opened and an
  // unresolvable buffer, each named on the error queue rather than thrown.
  {
    // **A write reaches queue.writeBuffer with the buffer resolved, the u64
    // offset narrowed to Number, and the payload passed through.** No encoder is
    // opened first — the write is a queue op.
    const { replayer, device } = await readyWithDevice();
    const bufH = handle(80, 1);
    replayer.replay(frameOf(storageBufferAt(bufH), 700n));
    const buffer = replayer.buffers.get(bufH);
    const data = new Uint8Array([0x12, 0x34, 0x56, 0x78, 0x9a]);
    replayer.replay(
      frameOf({ name: 'WriteBuffer', buffer: bufH, offset: 96n, data }, 701n)
    );
    const writes = device.bufferWrites;
    check(
      writes.length === 1 &&
        writes[0].buffer === buffer &&
        writes[0].offset === 96 &&
        writes[0].data === data &&
        replayer.pendingErrors === 0,
      'WriteBuffer records queue.writeBuffer(buffer, offset, data) with the buffer resolved'
    );
  }
  {
    // **A write of an unresolvable buffer is named on the error queue and
    // submits nothing.**
    const { replayer, device } = await readyWithDevice();
    replayer.replay(
      frameOf(
        {
          name: 'WriteBuffer',
          buffer: handle(80, 1),
          offset: 0n,
          data: new Uint8Array([0]),
        },
        701n
      )
    );
    const error = replayer.takeError();
    check(
      error !== null &&
        error.includes('80.1') &&
        device.bufferWrites.length === 0,
      `a write of an unresolvable buffer names it and submits nothing (${JSON.stringify(error)})`
    );
  }

  // ---- the pipeline barrier: the documented no-op --------------------------
  //
  // `PipelineBarrier` is recognised (not the dispatch `default` throw) and does
  // NOTHING: WebGPU tracks resource state itself, so there is no transition for
  // the replayer to record. The evidence for a no-op is negative — no method
  // reaches the encoder or its passes, no reply is queued, and no line lands on
  // the device's error queue — so that is what these two gates read back. The
  // populated barrier carries a non-empty buffer AND image list (with a `Some`
  // queue transfer) precisely so a replay that quietly acted on them would show;
  // the empty/global one pins the other shape.
  {
    // **A populated barrier, mid-frame after an encoder is open, touches
    // nothing.** The encoder's every spy array stays empty, so no `copy*`,
    // `clearBuffer`, `beginRenderPass` or `beginComputePass` was called; no reply
    // is in flight and no error is queued; and the replay did not throw.
    const { replayer, device } = await readyWithDevice();
    replayer.replay(frameOf(encoderCommand, 700n));
    let threw = null;
    try {
      replayer.replay(
        frameOf(
          {
            name: 'PipelineBarrier',
            buffers: [
              {
                buffer: handle(80, 1),
                from: 'ShaderWrite',
                to: 'TransferSrc',
                queueTransfer: { from: handle(82, 1), to: handle(83, 1) },
              },
            ],
            images: [
              {
                image: handle(90, 1),
                range: {
                  aspect: ['COLOR'],
                  baseMip: 1,
                  mipCount: 2,
                  baseLayer: 3,
                  layerCount: 4,
                },
                from: 'Undefined',
                to: 'ColorAttachment',
                queueTransfer: null,
              },
            ],
            global: false,
          },
          701n
        )
      );
    } catch (caught) {
      threw = caught;
    }
    const encoder = device.createdEncoders.at(-1);
    const untouched =
      encoder.beganPasses.length === 0 &&
      encoder.beganComputePasses.length === 0 &&
      encoder.bufferCopies.length === 0 &&
      encoder.bufferToImageCopies.length === 0 &&
      encoder.imageCopies.length === 0 &&
      encoder.bufferFills.length === 0;
    check(
      threw === null &&
        untouched &&
        !replayer.hasReplies &&
        replayer.inFlight === 0 &&
        replayer.pendingErrors === 0 &&
        replayer.takeError() === null,
      `a populated pipeline barrier records nothing on the encoder, queues no reply, and reports no error (threw ${String(threw)}, errors ${replayer.pendingErrors})`
    );
  }
  {
    // **A global-only barrier with empty lists is the same no-op**, exercised
    // even with no encoder open — a barrier with nothing to record is still
    // nothing to do, so it does not reach the error queue the copies would.
    const { replayer } = await readyWithDevice();
    let threw = null;
    try {
      replayer.replay(
        frameOf(
          { name: 'PipelineBarrier', buffers: [], images: [], global: true },
          700n
        )
      );
    } catch (caught) {
      threw = caught;
    }
    check(
      threw === null &&
        !replayer.hasReplies &&
        replayer.inFlight === 0 &&
        replayer.pendingErrors === 0 &&
        replayer.takeError() === null,
      `a global-only pipeline barrier is a silent no-op with no encoder open (threw ${String(threw)}, errors ${replayer.pendingErrors})`
    );
  }
}
