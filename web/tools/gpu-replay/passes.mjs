// Render pass arms, timestamps, depth-stencil attachments, occlusion/timestamp queries, and compute pass arms.

import { Replayer } from '../../engine/gpu-replay.js';
import {
  frameOf,
  handle,
  readyWithDevice,
  readyWithImages,
  settle,
  stubDevice,
} from './stubs.mjs';
import {
  check,
  checkEqual,
  decodeOneReply,
  emptyLayoutAt,
  storageBufferAt,
  sampledImageAt,
  viewOf,
  samplerAt,
  emptyPipelineLayoutAt,
  rasterReady,
  encoderCommand,
  openPass,
  openedPass,
  querySetCommand,
  beginComputePass,
  openedComputePass,
} from './harness.mjs';

/**
 * @param {object} ctx Shared fixture commands and helpers from `gpu-replay.mjs`.
 */
export async function runPasses(ctx) {
  const {
    images,
    stencilView,
    materialGroup,
    fullShader,
    computePipeline,
    graphicsPipeline,
    rasterFrame,
  } = ctx;

  // ---- the draw arms: a pipeline bound and a triangle drawn into a pass ----
  //
  // `BindGraphicsPipeline`, `BindGroup` and `Draw` record onto the render pass
  // the encoder opened, so a check reads the call the replayer made on the pass
  // (spied by `stubRenderPass`). None answers a reply and none has a browser
  // object to read back, so a malformed one — no pass open, an unresolvable
  // handle — leaves a line on the device's error queue instead of throwing.
  // `PushConstants` is refused outright, since WebGPU has none.

  // ---- a pass's timestamps reach the descriptor, or the pass does not open --
  //
  // **THE WHOLE OF `Capability::TimestampQuery` ON THIS BACKEND.** WebGPU takes
  // a timestamp only through a pass's `timestampWrites`, which is why the seam
  // has no free-standing write left; so if this replayer dropped the field, a
  // timed frame would replay as a frame that runs and measures nothing, and the
  // profiler would read two unwritten queries back as zeros and report them as a
  // duration. That is precisely the outcome the refusal this slice removed used
  // to prevent, so the field reaching the descriptor is checked here rather than
  // assumed — and a pair this replayer cannot honour abandons the pass rather
  // than opening an untimed one.
  {
    const timedSet = {
      name: 'CreateQuerySet',
      set: handle(92, 1),
      label: 'timers',
      kind: 'Timestamp',
      count: 4,
    };
    const timed = (writes) => ({ ...openPass, timestampWrites: writes });
    const timedCompute = (writes) => ({
      name: 'BeginComputePass',
      label: null,
      timestampWrites: writes,
    });
    const good = { set: handle(92, 1), beginningOfPass: 1, endOfPass: 3 };

    {
      const { replayer, device } = await readyWithDevice({
        device: stubDevice(['timestamp-query']),
      });
      replayer.replay(frameOf(timedSet, 599n));
      const querySet = replayer.querySets.get(timedSet.set).set;
      replayer.replay(frameOf(encoderCommand, 600n));
      replayer.replay(frameOf(timed(good), 601n));
      replayer.replay(frameOf({ name: 'EndRenderPass' }, 602n));
      replayer.replay(frameOf(timedCompute(good), 603n));
      const encoder = device.createdEncoders.at(-1);
      check(
        encoder.beganPasses.length === 1 &&
          encoder.beganPasses[0].timestampWrites?.querySet === querySet &&
          encoder.beganPasses[0].timestampWrites.beginningOfPassWriteIndex ===
            1 &&
          encoder.beganPasses[0].timestampWrites.endOfPassWriteIndex === 3,
        'a timed render pass carries the resolved query set and both indices, the way round they were sent'
      );
      check(
        encoder.beganComputePasses.length === 1 &&
          encoder.beganComputePasses[0].timestampWrites?.querySet ===
            querySet &&
          encoder.beganComputePasses[0].timestampWrites
            .beginningOfPassWriteIndex === 1 &&
          encoder.beganComputePasses[0].timestampWrites.endOfPassWriteIndex ===
            3,
        'and so does a timed compute pass'
      );
      check(
        replayer.pendingErrors === 0,
        'a timed pass on a device with the feature leaves the error queue empty'
      );
    }
    {
      // An untimed pass names no `timestampWrites` at all rather than a null
      // one: WebGPU refuses a descriptor whose member is present and not a
      // dictionary, so "absent" and "empty" are not the same thing here.
      const { replayer, device } = await readyWithDevice();
      openedPass(replayer, device);
      const encoder = device.createdEncoders.at(-1);
      check(
        !('timestampWrites' in encoder.beganPasses[0]),
        'an untimed pass omits the member rather than passing null'
      );
    }
    {
      // The three pairs this replayer refuses, each by name and each leaving no
      // pass open — a pass that opened untimed would be the silent-zero outcome
      // this whole field exists to prevent.
      const refusals = [
        [
          { set: handle(93, 1), beginningOfPass: 0, endOfPass: 1 },
          'no live set',
          'live set',
        ],
        [
          { set: handle(92, 1), beginningOfPass: 2, endOfPass: 2 },
          'the same query twice',
          'distinct',
        ],
        [
          { set: handle(92, 1), beginningOfPass: 0, endOfPass: 9 },
          'a query past the end',
          '4-query set',
        ],
      ];
      for (const [writes, what, expected] of refusals) {
        const { replayer, device } = await readyWithDevice({
          device: stubDevice(['timestamp-query']),
        });
        replayer.replay(frameOf(timedSet, 599n));
        replayer.replay(frameOf(encoderCommand, 600n));
        replayer.replay(frameOf(timed(writes), 601n));
        const error = replayer.takeError();
        const encoder = device.createdEncoders.at(-1);
        check(
          error !== null &&
            error.includes(expected) &&
            encoder.beganPasses.length === 0,
          `${what} is refused by name and opens no pass (${String(error)})`
        );
      }
    }
  }

  // ---- a depth-stencil attachment describes only the planes its view has ---
  //
  // **THE COST OF GETTING THIS WRONG IS THE WHOLE FRAME**, which is why it has
  // its own section. WebGPU refuses a depth-stencil attachment that carries
  // load/store ops for a plane the view does not have, and it refuses it at
  // `finish()` — so one stray `stencilLoadOp` on a `depth32float` shadow atlas
  // invalidates the command buffer and nothing in the frame is submitted at all,
  // including every pass that had nothing to do with it.
  //
  // `crcbl_hal::DepthStencilAttachment` carries all four ops whatever the
  // format, because the format already says which planes exist, so the replayer
  // has to put that back together — and from the *view*, not from the format
  // alone: a `depth-only` view of `depth24plus-stencil8` has no stencil plane
  // either. All three cases are driven here, against one `Format` that has no
  // stencil plane and one that has both, restricted two ways.
  {
    const { replayer, device } = await readyWithImages(images);
    // Built off the fixture's stencil view so the image handle resolves; the
    // format and aspect are what each case is about.
    const viewOf = (index, format, aspect) => ({
      ...stencilView,
      view: handle(index, 1),
      format,
      range: { ...stencilView.range, aspect },
    });
    const shadowAtlas = viewOf(200, 'D32_FLOAT', ['DEPTH']);
    const gbuffer = viewOf(201, 'D24_UNORM_S8_UINT', ['DEPTH', 'STENCIL']);
    const depthPlane = viewOf(202, 'D24_UNORM_S8_UINT', ['DEPTH']);
    replayer.replay(frameOf(shadowAtlas, 620n));
    replayer.replay(frameOf(gbuffer, 621n));
    replayer.replay(frameOf(depthPlane, 622n));
    replayer.replay(frameOf(encoderCommand, 623n));
    // One attachment description for all three, so the only thing that differs
    // between the passes below is which view it names.
    const passOver = (view) => ({
      ...openPass,
      depthStencilAttachment: {
        view,
        readOnly: false,
        depthLoad: 'Clear',
        depthStore: 'Store',
        stencilLoad: 'Clear',
        stencilStore: 'Discard',
        clear: { color: [0, 0, 0, 0], depth: 1, stencil: 9 },
      },
    });
    let sequence = 624n;
    for (const created of [shadowAtlas, gbuffer, depthPlane]) {
      replayer.replay(frameOf(passOver(created.view), sequence));
      replayer.replay(frameOf({ name: 'EndRenderPass' }, sequence + 1n));
      sequence += 2n;
    }
    const [onAtlas, onGbuffer, onDepthPlane] =
      device.createdEncoders.at(-1).beganPasses;
    checkEqual(
      onAtlas?.depthStencilAttachment,
      {
        view: replayer.imageViews.get(shadowAtlas.view),
        depthReadOnly: false,
        depthLoadOp: 'clear',
        depthStoreOp: 'store',
        depthClearValue: 1,
      },
      'a depth-only format reaches WebGPU with its depth ops and no stencil member at all'
    );
    checkEqual(
      onGbuffer?.depthStencilAttachment,
      {
        view: replayer.imageViews.get(gbuffer.view),
        depthReadOnly: false,
        depthLoadOp: 'clear',
        depthStoreOp: 'store',
        depthClearValue: 1,
        stencilReadOnly: false,
        stencilLoadOp: 'clear',
        stencilStoreOp: 'discard',
        stencilClearValue: 9,
      },
      'and a format with both planes keeps all four ops, which omitting them always would break'
    );
    checkEqual(
      onDepthPlane?.depthStencilAttachment,
      {
        view: replayer.imageViews.get(depthPlane.view),
        depthReadOnly: false,
        depthLoadOp: 'clear',
        depthStoreOp: 'store',
        depthClearValue: 1,
      },
      'and a depth-only *view* of that same format drops them too, which the format alone cannot tell'
    );
    check(
      replayer.pendingErrors === 0,
      'and none of the three leaves a line on the error queue'
    );
  }
  {
    // **A depth-stencil attachment whose planes are unknown is refused**, rather
    // than described as having none. Every path that files a view files its
    // planes beside it, so this is unreachable through a `CreateImageView` —
    // it is reached here by putting a view into the table behind the replayer's
    // back, which is what a future creation path that forgot would amount to.
    const { replayer, device } = await readyWithImages(images);
    const smuggled = handle(203, 1);
    replayer.imageViews.insert(smuggled, { of: 'a view from nowhere' });
    replayer.replay(frameOf(encoderCommand, 640n));
    replayer.replay(
      frameOf(
        {
          ...openPass,
          depthStencilAttachment: {
            view: smuggled,
            readOnly: false,
            depthLoad: 'Clear',
            depthStore: 'Store',
            stencilLoad: 'Clear',
            stencilStore: 'Discard',
            clear: { color: [0, 0, 0, 0], depth: 1, stencil: 9 },
          },
        },
        641n
      )
    );
    const reason = replayer.takeError();
    check(
      device.createdEncoders.at(-1).beganPasses.length === 0 &&
        String(reason).includes('no plane record for'),
      `a view with no plane record opens no pass and says so (${JSON.stringify(reason)})`
    );
  }

  const drawOf = (vertices, instances) => ({
    name: 'Draw',
    vertices,
    instances,
  });
  {
    // **A draw's two ranges become WebGPU's four counts.** `0..3` vertices and
    // `0..1` instances is three vertices of one instance, both from the origin.
    const { replayer, device } = await readyWithDevice();
    const pass = openedPass(replayer, device);
    replayer.replay(
      frameOf(drawOf({ start: 0, end: 3 }, { start: 0, end: 1 }), 602n)
    );
    checkEqual(
      pass.draws,
      [{ vertexCount: 3, instanceCount: 1, firstVertex: 0, firstInstance: 0 }],
      'a Draw records draw(vertexCount, instanceCount, firstVertex, firstInstance) from its ranges'
    );
    check(
      replayer.pendingErrors === 0,
      'a valid draw leaves the error queue empty'
    );
  }
  {
    // **Non-zero starts prove the spans are widths, not ends.** `2..5`/`1..3`
    // is three vertices and two instances, from vertex 2 and instance 1 — the
    // case that fails if the arm passed the range ends through as counts.
    const { replayer, device } = await readyWithDevice();
    const pass = openedPass(replayer, device);
    replayer.replay(
      frameOf(drawOf({ start: 2, end: 5 }, { start: 1, end: 3 }), 602n)
    );
    checkEqual(
      pass.draws,
      [{ vertexCount: 3, instanceCount: 2, firstVertex: 2, firstInstance: 1 }],
      'a Draw with non-zero range starts carries the widths and the firsts through'
    );
  }
  {
    // **A draw with no pass open is a mid-frame ordering fault** — the error
    // queue, not a throw that would take the rest of the frame down.
    const { replayer } = await readyWithDevice();
    replayer.replay(
      frameOf(drawOf({ start: 0, end: 3 }, { start: 0, end: 1 }), 602n)
    );
    const error = replayer.takeError();
    check(
      error !== null && error.includes('no render pass open'),
      `a draw with no pass open goes to the error queue (${JSON.stringify(error)})`
    );
  }
  {
    // **A SetViewport records setViewport with the six floats in order.** All six
    // are distinct so a transposition among them shows, and the depth range is a
    // non-default one so it is not confused with the rectangle.
    const { replayer, device } = await readyWithDevice();
    const pass = openedPass(replayer, device);
    replayer.replay(
      frameOf(
        {
          name: 'SetViewport',
          viewport: {
            x: 1,
            y: 2,
            width: 640,
            height: 480,
            depthMin: 0.25,
            depthMax: 0.75,
          },
        },
        602n
      )
    );
    checkEqual(
      pass.viewports,
      [{ x: 1, y: 2, width: 640, height: 480, minDepth: 0.25, maxDepth: 0.75 }],
      'a SetViewport records setViewport(x, y, width, height, minDepth, maxDepth)'
    );
    check(
      replayer.pendingErrors === 0,
      'a valid SetViewport leaves the error queue empty'
    );
  }
  {
    // **A SetViewport with no pass open is a mid-frame ordering fault** — the
    // error queue, not a throw.
    const { replayer } = await readyWithDevice();
    replayer.replay(
      frameOf(
        {
          name: 'SetViewport',
          viewport: {
            x: 0,
            y: 0,
            width: 1,
            height: 1,
            depthMin: 0,
            depthMax: 1,
          },
        },
        602n
      )
    );
    const error = replayer.takeError();
    check(
      error !== null && error.includes('no render pass open'),
      `a SetViewport with no pass open goes to the error queue (${JSON.stringify(error)})`
    );
  }
  {
    // **A SetScissor records setScissorRect with the four fields in order**, the
    // negative origin the signed wire carries passed straight through.
    const { replayer, device } = await readyWithDevice();
    const pass = openedPass(replayer, device);
    replayer.replay(
      frameOf(
        { name: 'SetScissor', rect: { x: -3, y: 4, width: 320, height: 200 } },
        602n
      )
    );
    checkEqual(
      pass.scissors,
      [{ x: -3, y: 4, width: 320, height: 200 }],
      'a SetScissor records setScissorRect(x, y, width, height)'
    );
    check(
      replayer.pendingErrors === 0,
      'a valid SetScissor leaves the error queue empty'
    );
  }
  {
    // **A SetScissor with no pass open is a mid-frame ordering fault.**
    const { replayer } = await readyWithDevice();
    replayer.replay(
      frameOf(
        { name: 'SetScissor', rect: { x: 0, y: 0, width: 1, height: 1 } },
        602n
      )
    );
    const error = replayer.takeError();
    check(
      error !== null && error.includes('no render pass open'),
      `a SetScissor with no pass open goes to the error queue (${JSON.stringify(error)})`
    );
  }
  {
    // **A SetStencilReference records setStencilReference with the whole u32**,
    // unnarrowed. The value is neither 0 — WebGPU's own initial value for a fresh
    // pass, which an arm that recorded nothing would be indistinguishable from —
    // nor byte-sized, so an arm that truncated it shows.
    const { replayer, device } = await readyWithDevice();
    const pass = openedPass(replayer, device);
    replayer.replay(
      frameOf({ name: 'SetStencilReference', reference: 0x00beef2a }, 603n)
    );
    checkEqual(
      pass.stencilReferences,
      [0x00beef2a],
      'a SetStencilReference records setStencilReference(reference)'
    );
    check(
      replayer.pendingErrors === 0,
      'a valid SetStencilReference leaves the error queue empty'
    );
  }
  {
    // **A SetStencilReference with no pass open is a mid-frame ordering fault**,
    // the judgement SetScissor above makes: the error queue, not a throw.
    const { replayer } = await readyWithDevice();
    replayer.replay(
      frameOf({ name: 'SetStencilReference', reference: 1 }, 603n)
    );
    const error = replayer.takeError();
    check(
      error !== null && error.includes('no render pass open'),
      `a SetStencilReference with no pass open goes to the error queue (${JSON.stringify(error)})`
    );
  }

  // ---- the query spine: a set, the three verbs, and the read that answers ----
  //
  // `Capability::OcclusionQuery` is declared supported on this backend, and this
  // is where the *arms* are held to it; probe group AE is where the values are.
  // The four commands are checked against what the replayer told the browser —
  // the `GPUQuerySetDescriptor`, the `resolveQuerySet` call recorded on the
  // encoder, the reply that came back — because none of them has a return value
  // and every one of them can go wrong quietly.
  /**
   * Creates `querySetCommand` on `replayer` and hands back its entry.
   *
   * @param {Replayer} replayer
   */
  const openedQuerySet = (replayer) => {
    replayer.replay(frameOf(querySetCommand, 610n));
    return replayer.querySets.get(querySetCommand.set);
  };
  {
    // **An Occlusion set reaches createQuerySet as `type: 'occlusion'` with the
    // count it was asked for**, and is filed under the handle wasm allocated.
    // The label crosses too: a descriptor with none passes none, which is
    // `#createBuffer`'s rule.
    const { replayer, device } = await readyWithDevice();
    const entry = openedQuerySet(replayer);
    checkEqual(
      device.createdQuerySets,
      [{ label: 'visibility', type: 'occlusion', count: 4 }],
      'a CreateQuerySet asks for a GPUQuerySet of the type and count the descriptor named'
    );
    check(
      entry !== undefined && entry.count === 4,
      'and files it under its handle with the count the range checks need'
    );
    check(
      replayer.pendingErrors === 0,
      'a valid CreateQuerySet leaves the error queue empty'
    );
  }
  {
    // **A Timestamp set follows the browser's own feature, and the statistics
    // kind is refused whatever the device has.** `GPUQueryType` has no
    // statistics member at all; `'timestamp'` needs `'timestamp-query'`, and
    // `createQuerySet` on a device without it throws — so it is refused by name
    // here instead, which puts the diagnosis on this command rather than on an
    // uncaught validation error a frame later.
    const { replayer, device } = await readyWithDevice();
    replayer.replay(frameOf({ ...querySetCommand, kind: 'Timestamp' }, 610n));
    replayer.replay(
      frameOf(
        { ...querySetCommand, set: handle(91, 1), kind: 'PipelineStatistics' },
        611n
      )
    );
    const first = replayer.takeError();
    const second = replayer.takeError();
    check(
      first !== null &&
        first.includes('timestamp-query') &&
        second !== null &&
        second.includes('PipelineStatistics') &&
        device.createdQuerySets.length === 0 &&
        replayer.querySets.get(querySetCommand.set) === undefined,
      `a timestamp set without the feature and a statistics set are both refused (${JSON.stringify([first, second])})`
    );
  }
  {
    // **And the same Timestamp set is created, as `type: 'timestamp'`, on a
    // device that opened with the feature.** Without this the refusal above
    // would pass just as well against a replayer that refused the kind
    // unconditionally, which is what it used to do — and the whole browser half
    // of `Capability::TimestampQuery` is that it no longer does.
    const { replayer, device } = await readyWithDevice({
      device: stubDevice(['timestamp-query']),
    });
    replayer.replay(frameOf({ ...querySetCommand, kind: 'Timestamp' }, 610n));
    checkEqual(
      device.createdQuerySets,
      [{ label: 'visibility', type: 'timestamp', count: 4 }],
      'a timestamp set on a device that has the feature is created as timestamp'
    );
    check(
      replayer.pendingErrors === 0 &&
        replayer.querySets.get(querySetCommand.set) !== undefined,
      'and is filed under its handle with no error'
    );
  }
  {
    // **A DestroyQuerySet destroys the set and releases the slot**, and a destroy
    // naming nothing live is a no-op — the ordinary case here, since a caller
    // that asked for a timestamp set got an `Err` and destroys its handle anyway.
    const { replayer } = await readyWithDevice();
    const entry = openedQuerySet(replayer);
    let thrown = null;
    try {
      replayer.replay(
        frameOf({ name: 'DestroyQuerySet', set: handle(90, 7) }, 611n)
      );
      replayer.replay(
        frameOf({ name: 'DestroyQuerySet', set: handle(99, 1) }, 612n)
      );
    } catch (error) {
      thrown = error;
    }
    check(
      thrown === null &&
        entry.set.destroys === 0 &&
        replayer.querySets.get(querySetCommand.set) !== undefined,
      `a stale generation and an empty slot are both no-ops (${String(thrown)})`
    );
    replayer.replay(
      frameOf({ name: 'DestroyQuerySet', set: querySetCommand.set }, 613n)
    );
    check(
      entry.set.destroys === 1 &&
        replayer.querySets.get(querySetCommand.set) === undefined,
      'and destroying it by its own handle destroys the GPUQuerySet and frees the slot'
    );
  }
  {
    // **A ResetQuerySet records nothing at all**, because WebGPU has no reset —
    // and it still checks its range, which is the only reason the command
    // crosses. A valid one touches neither the encoder nor the error queue.
    const { replayer, device } = await readyWithDevice();
    openedQuerySet(replayer);
    replayer.replay(frameOf(encoderCommand, 620n));
    const encoder = device.createdEncoders.at(-1);
    replayer.replay(
      frameOf(
        {
          name: 'ResetQuerySet',
          set: querySetCommand.set,
          firstQuery: 1,
          queryCount: 3,
        },
        621n
      )
    );
    check(
      encoder.queryResolves.length === 0 && replayer.pendingErrors === 0,
      'a ResetQuerySet inside its set records nothing and reports nothing'
    );
    replayer.replay(
      frameOf(
        {
          name: 'ResetQuerySet',
          set: querySetCommand.set,
          firstQuery: 2,
          queryCount: 3,
        },
        622n
      )
    );
    const error = replayer.takeError();
    check(
      error !== null && error.includes('4-query set'),
      `a reset running past the set's count names the set's size (${JSON.stringify(error)})`
    );
  }
  {
    // **A ResolveQuerySet reaches the encoder with the set and destination
    // resolved and the u64 offset narrowed.** The offset is 256 rather than 0 —
    // zero is what a dropped field reads as, and it is also the only value that
    // satisfies the alignment rule by accident.
    const { replayer, device } = await readyWithDevice();
    const entry = openedQuerySet(replayer);
    const dstH = handle(92, 1);
    replayer.replay(
      frameOf(
        {
          ...storageBufferAt(dstH),
          usage: ['QUERY_RESOLVE', 'TRANSFER_SRC'],
        },
        619n
      )
    );
    const dst = replayer.buffers.get(dstH);
    replayer.replay(frameOf(encoderCommand, 620n));
    const encoder = device.createdEncoders.at(-1);
    replayer.replay(
      frameOf(
        {
          name: 'ResolveQuerySet',
          set: querySetCommand.set,
          firstQuery: 1,
          queryCount: 2,
          dst: dstH,
          dstOffset: 256n,
        },
        621n
      )
    );
    checkEqual(
      encoder.queryResolves,
      [{ set: entry.set, firstQuery: 1, queryCount: 2, dst, dstOffset: 256 }],
      'a ResolveQuerySet records resolveQuerySet(set, firstQuery, queryCount, dst, dstOffset)'
    );
    check(
      replayer.pendingErrors === 0,
      'a valid ResolveQuerySet leaves the error queue empty'
    );
  }
  {
    // **The two rules WebGPU imposes on a resolve destination are refused by
    // name, and nothing is recorded either time.** A misaligned offset and a
    // buffer without `QUERY_RESOLVE` are both validation errors the browser
    // would report out of band — a frame later, attributed to nothing — so
    // catching them at the command is the whole point.
    const { replayer, device } = await readyWithDevice();
    openedQuerySet(replayer);
    const alignedH = handle(93, 1);
    const wrongUsageH = handle(94, 1);
    replayer.replay(
      frameOf({ ...storageBufferAt(alignedH), usage: ['QUERY_RESOLVE'] }, 617n)
    );
    replayer.replay(
      frameOf(
        { ...storageBufferAt(wrongUsageH), usage: ['TRANSFER_DST'] },
        618n
      )
    );
    replayer.replay(frameOf(encoderCommand, 620n));
    const encoder = device.createdEncoders.at(-1);
    const resolve = {
      name: 'ResolveQuerySet',
      set: querySetCommand.set,
      firstQuery: 0,
      queryCount: 1,
      dst: alignedH,
      dstOffset: 128n,
    };
    replayer.replay(frameOf(resolve, 621n));
    const misaligned = replayer.takeError();
    replayer.replay(
      frameOf({ ...resolve, dst: wrongUsageH, dstOffset: 0n }, 622n)
    );
    const unusable = replayer.takeError();
    check(
      misaligned !== null &&
        misaligned.includes('128') &&
        misaligned.includes('256') &&
        unusable !== null &&
        unusable.includes('QUERY_RESOLVE') &&
        encoder.queryResolves.length === 0,
      `a misaligned offset and a destination without QUERY_RESOLVE are both named (${JSON.stringify([misaligned, unusable])})`
    );
  }
  {
    // **A ResolveQuerySet inside an open pass is a mid-frame ordering fault**,
    // because `resolveQuerySet` is a `GPUCommandEncoder` method: the error queue,
    // not a throw, and nothing recorded.
    const { replayer, device } = await readyWithDevice();
    openedQuerySet(replayer);
    const dstH = handle(95, 1);
    replayer.replay(
      frameOf({ ...storageBufferAt(dstH), usage: ['QUERY_RESOLVE'] }, 619n)
    );
    openedPass(replayer, device);
    const encoder = device.createdEncoders.at(-1);
    replayer.replay(
      frameOf(
        {
          name: 'ResolveQuerySet',
          set: querySetCommand.set,
          firstQuery: 0,
          queryCount: 1,
          dst: dstH,
          dstOffset: 0n,
        },
        621n
      )
    );
    const error = replayer.takeError();
    check(
      error !== null &&
        error.includes('open pass') &&
        encoder.queryResolves.length === 0,
      `a resolve inside a pass names the ordering fault and records nothing (${JSON.stringify(error)})`
    );
  }
  {
    // **A QueryResults answers with the values the map produced**, by way of the
    // resolve-copy-map WebGPU forces: there is no accessor on a `GPUQuerySet`, so
    // the read is a scratch QUERY_RESOLVE buffer, a copy into a mappable one, a
    // submit and a `mapAsync`. The stub buffer's mapped bytes are `offset + i`
    // modulo 251, so the two `u64`s that come back are a value neither zeroed nor
    // constant — which is what an arm answering an empty allocation would give.
    const { replayer, device } = await readyWithDevice();
    openedQuerySet(replayer);
    replayer.clear();
    replayer.replay(
      frameOf(
        {
          name: 'QueryResults',
          set: querySetCommand.set,
          firstQuery: 1,
          queryCount: 2,
        },
        630n
      )
    );
    await settle();
    const reply = decodeOneReply(replayer.replies);
    const scratch = device.created.slice(-2);
    check(
      reply?.tag === 'QueryResults' &&
        reply.sequence === 630n &&
        reply.firstQuery === 1 &&
        reply.values.length === 2 &&
        reply.values.some((value) => value !== 0n),
      `a QueryResults answers its own sequence with one u64 per query (${JSON.stringify(reply, (_, v) => (typeof v === 'bigint' ? String(v) : v))})`
    );
    checkEqual(
      scratch.map((desc) => ({ size: desc.size, usage: desc.usage })),
      [
        { size: 16, usage: 0x0200 | 0x0004 },
        { size: 16, usage: 0x0008 | 0x0001 },
      ],
      'and it sized both scratch buffers at 8 bytes a query — QUERY_RESOLVE|COPY_SRC, then COPY_DST|MAP_READ'
    );
    check(
      device.submissions.length === 1 && replayer.pendingErrors === 0,
      'the resolve and the copy went in one submission and nothing was reported'
    );
  }
  {
    // **A QueryResults the replayer cannot serve still answers**, with an empty
    // list and the reason on the error queue. `Reply::QueryResults` has no failed
    // counterpart, and a sequence nobody answers is one wasm waits on for ever —
    // so empty is how this reply says "no values", and the seam never asks for
    // zero of them.
    const { replayer } = await readyWithDevice();
    openedQuerySet(replayer);
    replayer.clear();
    replayer.replay(
      frameOf(
        {
          name: 'QueryResults',
          set: querySetCommand.set,
          firstQuery: 3,
          queryCount: 2,
        },
        631n
      )
    );
    await settle();
    const reply = decodeOneReply(replayer.replies);
    const error = replayer.takeError();
    check(
      reply?.tag === 'QueryResults' &&
        reply.sequence === 631n &&
        reply.values.length === 0 &&
        error !== null &&
        error.includes('4-query set'),
      `an unservable read answers an empty list and names why (${JSON.stringify(error)})`
    );
  }
  {
    // **A BindIndexBuffer reaches the pass with the buffer resolved, the format
    // lowercased to WebGPU's spelling, and the u64 offset narrowed.** `Uint16`
    // becomes `'uint16'` — the case that fails if the arm passed the HAL spelling
    // straight through.
    const { replayer, device } = await readyWithDevice();
    const bufH = handle(80, 1);
    replayer.replay(frameOf(storageBufferAt(bufH), 700n));
    const buffer = replayer.buffers.get(bufH);
    const pass = openedPass(replayer, device);
    replayer.replay(
      frameOf(
        {
          name: 'BindIndexBuffer',
          buffer: bufH,
          offset: 48n,
          format: 'Uint16',
        },
        602n
      )
    );
    checkEqual(
      pass.indexBuffers,
      [{ buffer, format: 'uint16', offset: 48 }],
      'a BindIndexBuffer records setIndexBuffer(buffer, format, offset) with the buffer resolved'
    );
    check(
      replayer.pendingErrors === 0,
      'a valid BindIndexBuffer leaves the error queue empty'
    );
  }
  {
    // **A BindIndexBuffer of an unresolvable buffer is named on the error queue.**
    const { replayer, device } = await readyWithDevice();
    const pass = openedPass(replayer, device);
    replayer.replay(
      frameOf(
        {
          name: 'BindIndexBuffer',
          buffer: handle(80, 1),
          offset: 0n,
          format: 'Uint32',
        },
        602n
      )
    );
    const error = replayer.takeError();
    check(
      error !== null &&
        error.includes('80.1') &&
        pass.indexBuffers.length === 0,
      `a BindIndexBuffer of an unresolvable buffer names it and binds nothing (${JSON.stringify(error)})`
    );
  }
  {
    // **A DrawIndexed's two ranges become five WebGPU counts with the signed
    // baseVertex between them.** `12..30`/`2..6` with baseVertex `-7` is eighteen
    // indices of four instances, from index 12 and instance 2, minus seven
    // vertices — the non-zero, negative case that fails if the arm mixed the
    // firsts, the spans or the sign.
    const { replayer, device } = await readyWithDevice();
    const pass = openedPass(replayer, device);
    replayer.replay(
      frameOf(
        {
          name: 'DrawIndexed',
          indices: { start: 12, end: 30 },
          baseVertex: -7,
          instances: { start: 2, end: 6 },
        },
        602n
      )
    );
    checkEqual(
      pass.indexedDraws,
      [
        {
          indexCount: 18,
          instanceCount: 4,
          firstIndex: 12,
          baseVertex: -7,
          firstInstance: 2,
        },
      ],
      'a DrawIndexed records drawIndexed(indexCount, instanceCount, firstIndex, baseVertex, firstInstance)'
    );
    check(
      replayer.pendingErrors === 0,
      'a valid DrawIndexed leaves the error queue empty'
    );
  }
  {
    // **A DrawIndexed with no pass open is a mid-frame ordering fault.**
    const { replayer } = await readyWithDevice();
    replayer.replay(
      frameOf(
        {
          name: 'DrawIndexed',
          indices: { start: 0, end: 3 },
          baseVertex: 0,
          instances: { start: 0, end: 1 },
        },
        602n
      )
    );
    const error = replayer.takeError();
    check(
      error !== null && error.includes('no render pass open'),
      `a DrawIndexed with no pass open goes to the error queue (${JSON.stringify(error)})`
    );
  }
  {
    // **A DrawIndirect with drawCount 2 UNROLLS into two drawIndirect calls**, at
    // `offset` and `offset + stride`. WebGPU's `drawIndirect` is single-draw, so a
    // HAL multi-draw becomes one call per argument structure the stride steps
    // over — the case that fails if the arm emitted one call or forgot the stride.
    const { replayer, device } = await readyWithDevice();
    const bufH = handle(90, 1);
    replayer.replay(frameOf(storageBufferAt(bufH), 700n));
    const buffer = replayer.buffers.get(bufH);
    const pass = openedPass(replayer, device);
    replayer.replay(
      frameOf(
        {
          name: 'DrawIndirect',
          buffer: bufH,
          offset: 64n,
          drawCount: 2,
          stride: 16,
        },
        602n
      )
    );
    checkEqual(
      pass.indirectDraws,
      [
        { buffer, offset: 64 },
        { buffer, offset: 80 },
      ],
      'a DrawIndirect of drawCount 2 unrolls into drawIndirect(buffer, 64) and drawIndirect(buffer, 80)'
    );
    check(
      replayer.pendingErrors === 0,
      'a valid DrawIndirect leaves the error queue empty'
    );
  }
  {
    // **A DrawIndirect of an unresolvable buffer is named on the error queue** and
    // draws nothing — {@link bindIndexBuffer}'s judgement.
    const { replayer, device } = await readyWithDevice();
    const pass = openedPass(replayer, device);
    replayer.replay(
      frameOf(
        {
          name: 'DrawIndirect',
          buffer: handle(90, 1),
          offset: 0n,
          drawCount: 1,
          stride: 16,
        },
        602n
      )
    );
    const error = replayer.takeError();
    check(
      error !== null &&
        error.includes('90.1') &&
        pass.indirectDraws.length === 0,
      `a DrawIndirect of an unresolvable buffer names it and draws nothing (${JSON.stringify(error)})`
    );
  }
  {
    // **A DrawIndexedIndirect with drawCount 2 UNROLLS into two
    // drawIndexedIndirect calls**, at `offset` and `offset + stride` — the indexed
    // twin of the DrawIndirect unroll above.
    const { replayer, device } = await readyWithDevice();
    const bufH = handle(91, 1);
    replayer.replay(frameOf(storageBufferAt(bufH), 700n));
    const buffer = replayer.buffers.get(bufH);
    const pass = openedPass(replayer, device);
    replayer.replay(
      frameOf(
        {
          name: 'DrawIndexedIndirect',
          buffer: bufH,
          offset: 80n,
          drawCount: 2,
          stride: 20,
        },
        602n
      )
    );
    checkEqual(
      pass.indexedIndirectDraws,
      [
        { buffer, offset: 80 },
        { buffer, offset: 100 },
      ],
      'a DrawIndexedIndirect of drawCount 2 unrolls into drawIndexedIndirect(buffer, 80) and drawIndexedIndirect(buffer, 100)'
    );
    check(
      replayer.pendingErrors === 0,
      'a valid DrawIndexedIndirect leaves the error queue empty'
    );
  }
  {
    // **A DrawIndexedIndirect of an unresolvable buffer is named on the error
    // queue** and draws nothing.
    const { replayer, device } = await readyWithDevice();
    const pass = openedPass(replayer, device);
    replayer.replay(
      frameOf(
        {
          name: 'DrawIndexedIndirect',
          buffer: handle(91, 1),
          offset: 0n,
          drawCount: 1,
          stride: 20,
        },
        602n
      )
    );
    const error = replayer.takeError();
    check(
      error !== null &&
        error.includes('91.1') &&
        pass.indexedIndirectDraws.length === 0,
      `a DrawIndexedIndirect of an unresolvable buffer names it and draws nothing (${JSON.stringify(error)})`
    );
  }
  {
    // **A bound pipeline reaches the pass as the resolved GPURenderPipeline.**
    // The corpus pipeline is built first, exactly as the section above does, so
    // its handle resolves; the pass then gets that same object.
    const { replayer, device } = await rasterReady();
    rasterFrame(replayer);
    replayer.replay(frameOf(graphicsPipeline, 503n));
    const pipeline = replayer.graphicsPipelines.get(graphicsPipeline.pipeline);
    const pass = openedPass(replayer, device);
    replayer.replay(
      frameOf(
        { name: 'BindGraphicsPipeline', pipeline: graphicsPipeline.pipeline },
        602n
      )
    );
    check(
      pass.setPipelines.length === 1 &&
        pass.setPipelines[0] === pipeline &&
        replayer.pendingErrors === 0,
      'BindGraphicsPipeline sets the resolved pipeline on the pass and queues no error'
    );
  }
  {
    // **An unresolvable pipeline handle is named on the error queue**, as
    // `index.generation`, and nothing is set on the pass.
    const { replayer, device } = await readyWithDevice();
    const pass = openedPass(replayer, device);
    replayer.replay(
      frameOf({ name: 'BindGraphicsPipeline', pipeline: handle(9, 4) }, 602n)
    );
    const error = replayer.takeError();
    check(
      pass.setPipelines.length === 0 && error !== null && error.includes('9.4'),
      `an unresolvable pipeline handle goes to the error queue naming it (${JSON.stringify(error)})`
    );
  }
  {
    // **Binding a pipeline with no pass open is a mid-frame ordering fault.**
    const { replayer } = await readyWithDevice();
    replayer.replay(
      frameOf({ name: 'BindGraphicsPipeline', pipeline: handle(1, 1) }, 602n)
    );
    const error = replayer.takeError();
    check(
      error !== null && error.includes('no render pass open'),
      `binding a pipeline with no pass open goes to the error queue (${JSON.stringify(error)})`
    );
  }
  {
    // **A bound group reaches the pass with its slot and dynamic offsets.** The
    // fixture's material group is built against resources at the handles it
    // names — the bind-group section's own setup — so its handle resolves.
    const { replayer, device } = await readyWithDevice();
    const bufA = materialGroup.entries[0].resource.buffer;
    const bufB = materialGroup.entries[3].resource.buffer;
    const view = materialGroup.entries[1].resource.view;
    const sampler = materialGroup.entries[2].resource.sampler;
    const image = handle(220, 1);
    replayer.replay(frameOf(emptyLayoutAt(materialGroup.layout), 200n));
    replayer.replay(frameOf(storageBufferAt(bufA), 201n));
    replayer.replay(frameOf(storageBufferAt(bufB), 202n));
    replayer.replay(frameOf(sampledImageAt(image), 203n));
    replayer.replay(frameOf(viewOf(view, image), 204n));
    replayer.replay(frameOf(samplerAt(sampler), 205n));
    replayer.replay(frameOf(materialGroup, 206n));
    const group = replayer.bindGroups.get(materialGroup.group);
    const pass = openedPass(replayer, device);
    replayer.replay(
      frameOf(
        {
          name: 'BindGroup',
          slot: 3,
          group: materialGroup.group,
          dynamicOffsets: [16, 32],
          layout: handle(7, 7),
        },
        602n
      )
    );
    check(
      pass.setBindGroups.length === 1 &&
        pass.setBindGroups[0].slot === 3 &&
        pass.setBindGroups[0].group === group &&
        replayer.pendingErrors === 0,
      'BindGroup sets the resolved group on its slot and queues no error'
    );
    checkEqual(
      pass.setBindGroups[0].dynamicOffsets,
      [16, 32],
      'and the dynamic offsets reach setBindGroup as given'
    );
  }
  {
    // **An unresolvable group handle is named on the error queue.**
    const { replayer, device } = await readyWithDevice();
    const pass = openedPass(replayer, device);
    replayer.replay(
      frameOf(
        {
          name: 'BindGroup',
          slot: 0,
          group: handle(5, 2),
          dynamicOffsets: [],
          layout: handle(7, 7),
        },
        602n
      )
    );
    const error = replayer.takeError();
    check(
      pass.setBindGroups.length === 0 &&
        error !== null &&
        error.includes('5.2'),
      `an unresolvable group handle goes to the error queue naming it (${JSON.stringify(error)})`
    );
  }
  {
    // **Binding a group with NEITHER pass open is a mid-frame ordering fault.**
    // The arm is generalized to bind onto whichever pass is open, so its refusal
    // names both.
    const { replayer } = await readyWithDevice();
    replayer.replay(
      frameOf(
        {
          name: 'BindGroup',
          slot: 0,
          group: handle(1, 1),
          dynamicOffsets: [],
          layout: handle(7, 7),
        },
        602n
      )
    );
    const error = replayer.takeError();
    check(
      error !== null && error.includes('no render or compute pass open'),
      `binding a group with no pass open goes to the error queue (${JSON.stringify(error)})`
    );
  }
  {
    // **PushConstants is refused outright and does not throw.** WebGPU has no
    // push constants, so a range never survives `createPipelineLayout` and a
    // valid stream never reaches this arm; a hand-written one is named here
    // rather than falling to the dispatch's throwing default.
    const { replayer } = await readyWithDevice();
    let thrown = null;
    try {
      replayer.replay(
        frameOf(
          {
            name: 'PushConstants',
            stages: ['VERTEX', 'FRAGMENT'],
            offset: 16,
            data: new Uint8Array([0xde, 0xad, 0xbe, 0xef]),
            layout: handle(1, 1),
          },
          602n
        )
      );
    } catch (error) {
      thrown = error;
    }
    const error = replayer.takeError();
    check(
      thrown === null && error !== null && error.includes('no push constants'),
      `PushConstants is refused on the error queue without throwing (threw ${String(thrown)}, said ${JSON.stringify(error)})`
    );
  }

  // ---- the compute-pass arms: a pipeline bound and a dispatch recorded -----
  //
  // `BeginComputePass`, `BindComputePipeline`, `Dispatch` and `EndComputePass`
  // record onto the compute pass the encoder opened (spied by
  // `stubComputePass`); `BindGroup` binds onto WHICHEVER pass is open — here the
  // compute one, which is what proves the generalized arm; and
  // `CopyBufferToBuffer` records onto the encoder itself. None answers a reply,
  // so a malformed one — no pass open, an unresolvable handle — leaves a line on
  // the device's error queue instead of throwing.
  {
    // **A compute pass opens on the encoder and is kept for the arms that
    // follow.** The device records the descriptor and hands the pass back.
    const { replayer, device } = await readyWithDevice();
    const pass = openedComputePass(replayer, device);
    check(
      pass !== null &&
        pass !== undefined &&
        device.createdEncoders.at(-1).beganComputePasses.length === 1 &&
        replayer.pendingErrors === 0,
      'BeginComputePass opens a compute pass on the encoder and queues no error'
    );
  }
  {
    // **A compute pass with no encoder open is a mid-frame ordering fault** — the
    // error queue, not a throw.
    const { replayer } = await readyWithDevice();
    replayer.replay(frameOf(beginComputePass, 701n));
    const error = replayer.takeError();
    check(
      error !== null && error.includes('no command encoder open'),
      `a compute pass begun with no encoder goes to the error queue (${JSON.stringify(error)})`
    );
  }
  {
    // **A bound compute pipeline reaches the pass as the resolved
    // GPUComputePipeline.** The corpus compute pipeline is built first — its
    // shader and layout, then the pipeline — so its handle resolves; the pass
    // then gets that same object.
    const { replayer, device } = await readyWithDevice();
    replayer.replay(frameOf(fullShader, 690n));
    replayer.replay(
      frameOf(emptyPipelineLayoutAt(computePipeline.layout), 691n)
    );
    replayer.replay(frameOf(computePipeline, 692n));
    const pipeline = replayer.computePipelines.get(computePipeline.pipeline);
    const pass = openedComputePass(replayer, device);
    replayer.replay(
      frameOf(
        { name: 'BindComputePipeline', pipeline: computePipeline.pipeline },
        702n
      )
    );
    check(
      pass.setPipelines.length === 1 &&
        pass.setPipelines[0] === pipeline &&
        replayer.pendingErrors === 0,
      'BindComputePipeline sets the resolved pipeline on the compute pass and queues no error'
    );
  }
  {
    // **An unresolvable compute pipeline handle is named on the error queue.**
    const { replayer, device } = await readyWithDevice();
    const pass = openedComputePass(replayer, device);
    replayer.replay(
      frameOf({ name: 'BindComputePipeline', pipeline: handle(9, 4) }, 702n)
    );
    const error = replayer.takeError();
    check(
      pass.setPipelines.length === 0 && error !== null && error.includes('9.4'),
      `an unresolvable compute pipeline handle goes to the error queue naming it (${JSON.stringify(error)})`
    );
  }
  {
    // **Binding a compute pipeline with no compute pass open is a mid-frame
    // ordering fault.**
    const { replayer } = await readyWithDevice();
    replayer.replay(
      frameOf({ name: 'BindComputePipeline', pipeline: handle(1, 1) }, 702n)
    );
    const error = replayer.takeError();
    check(
      error !== null && error.includes('no compute pass open'),
      `binding a compute pipeline with no pass open goes to the error queue (${JSON.stringify(error)})`
    );
  }
  {
    // **A dispatch's three counts reach dispatchWorkgroups unchanged.**
    const { replayer, device } = await readyWithDevice();
    const pass = openedComputePass(replayer, device);
    replayer.replay(frameOf({ name: 'Dispatch', x: 4, y: 3, z: 2 }, 702n));
    checkEqual(
      pass.dispatches,
      [{ x: 4, y: 3, z: 2 }],
      'a Dispatch records dispatchWorkgroups(x, y, z)'
    );
    check(
      replayer.pendingErrors === 0,
      'a valid dispatch leaves the error queue empty'
    );
  }
  {
    // **A dispatch with no compute pass open is a mid-frame ordering fault.**
    const { replayer } = await readyWithDevice();
    replayer.replay(frameOf({ name: 'Dispatch', x: 1, y: 1, z: 1 }, 702n));
    const error = replayer.takeError();
    check(
      error !== null && error.includes('no compute pass open'),
      `a dispatch with no compute pass open goes to the error queue (${JSON.stringify(error)})`
    );
  }
  {
    // **An indirect dispatch reaches dispatchWorkgroupsIndirect with the buffer
    // it names and its offset narrowed to Number.** NOT unrolled, unlike the
    // indirect draws: WebGPU's indirect dispatch is a single dispatch and so is
    // the HAL call, so exactly one call is made whatever the offset.
    const { replayer, device } = await readyWithDevice();
    const bufH = handle(92, 1);
    replayer.replay(frameOf(storageBufferAt(bufH), 700n));
    const buffer = replayer.buffers.get(bufH);
    const pass = openedComputePass(replayer, device);
    replayer.replay(
      frameOf({ name: 'DispatchIndirect', buffer: bufH, offset: 96n }, 702n)
    );
    checkEqual(
      pass.indirectDispatches,
      [{ buffer, offset: 96 }],
      'a DispatchIndirect records dispatchWorkgroupsIndirect(buffer, 96) exactly once'
    );
    check(
      pass.dispatches.length === 0 && replayer.pendingErrors === 0,
      `a valid DispatchIndirect records no direct dispatch and leaves the error queue empty (${pass.dispatches.length} direct)`
    );
  }
  {
    // **An indirect dispatch of an unresolvable buffer is named on the error
    // queue** and dispatches nothing — the indirect draws' judgement.
    const { replayer, device } = await readyWithDevice();
    const pass = openedComputePass(replayer, device);
    replayer.replay(
      frameOf(
        { name: 'DispatchIndirect', buffer: handle(92, 1), offset: 0n },
        702n
      )
    );
    const error = replayer.takeError();
    check(
      error !== null &&
        error.includes('92.1') &&
        pass.indirectDispatches.length === 0,
      `a DispatchIndirect of an unresolvable buffer names it and dispatches nothing (${JSON.stringify(error)})`
    );
  }
  {
    // **An indirect dispatch with no compute pass open is a mid-frame ordering
    // fault**, exactly as the direct one is.
    const { replayer } = await readyWithDevice();
    replayer.replay(
      frameOf(
        { name: 'DispatchIndirect', buffer: handle(92, 1), offset: 0n },
        702n
      )
    );
    const error = replayer.takeError();
    check(
      error !== null && error.includes('no compute pass open'),
      `a DispatchIndirect with no compute pass open goes to the error queue (${JSON.stringify(error)})`
    );
  }
  {
    // **A bind group binds onto the OPEN COMPUTE pass** — the whole point of the
    // generalized arm, which used to guard on a render pass alone. The fixture's
    // material group is built against resources at the handles it names so its
    // handle resolves, then a compute pass is opened and the group bound onto it.
    const { replayer, device } = await readyWithDevice();
    const bufA = materialGroup.entries[0].resource.buffer;
    const bufB = materialGroup.entries[3].resource.buffer;
    const view = materialGroup.entries[1].resource.view;
    const sampler = materialGroup.entries[2].resource.sampler;
    const image = handle(220, 1);
    replayer.replay(frameOf(emptyLayoutAt(materialGroup.layout), 200n));
    replayer.replay(frameOf(storageBufferAt(bufA), 201n));
    replayer.replay(frameOf(storageBufferAt(bufB), 202n));
    replayer.replay(frameOf(sampledImageAt(image), 203n));
    replayer.replay(frameOf(viewOf(view, image), 204n));
    replayer.replay(frameOf(samplerAt(sampler), 205n));
    replayer.replay(frameOf(materialGroup, 206n));
    const group = replayer.bindGroups.get(materialGroup.group);
    const pass = openedComputePass(replayer, device);
    replayer.replay(
      frameOf(
        {
          name: 'BindGroup',
          slot: 1,
          group: materialGroup.group,
          dynamicOffsets: [8],
          layout: handle(7, 7),
        },
        702n
      )
    );
    check(
      pass.setBindGroups.length === 1 &&
        pass.setBindGroups[0].slot === 1 &&
        pass.setBindGroups[0].group === group &&
        replayer.pendingErrors === 0,
      'BindGroup binds onto the open compute pass — the generalized arm reaches both'
    );
    checkEqual(
      pass.setBindGroups[0].dynamicOffsets,
      [8],
      'and the dynamic offsets reach the compute pass setBindGroup as given'
    );
  }
  {
    // **Ending a compute pass with none open is a malformed stream**, into the
    // error queue rather than thrown.
    const { replayer } = await readyWithDevice();
    replayer.replay(frameOf({ name: 'EndComputePass' }, 702n));
    const error = replayer.takeError();
    check(
      error !== null && error.includes('with none open'),
      `ending a compute pass with none open goes to the error queue (${JSON.stringify(error)})`
    );
  }
}
