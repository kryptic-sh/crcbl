// Adapter enumeration, device requests, surfaces, presentation, and handle-table checks.

import {
  HandleTable,
  ReplayError,
  Replayer,
  SurfaceError,
  halAdapterInfoFor,
  halDeviceCapsFor,
  halFeaturesFor,
  halLimitsFor,
} from '../../engine/gpu-replay.js';
import {
  FROM_FIXTURE,
  frameOf,
  handle,
  openDevice,
  openingAdapter,
  readyWithDevice,
  settle,
  stubAdapter,
  stubCanvas,
  stubDevice,
  stubGpu,
  stubLimits,
} from './stubs.mjs';
import {
  NO_ADAPTER_REASON,
  MAX_REASON_CHARS,
  check,
  checkEqual,
  decodeOneReply,
  shown,
  expectedReplies,
} from './harness.mjs';

/**
 * @param {object} ctx Shared fixture commands and helpers from `gpu-replay.mjs`.
 */
export async function runSession(ctx) {
  const {
    commands,
    enumerate,
    requestDevice,
    createSurface,
    destroySurface,
    createOffscreenSurface,
    createSwapchain,
    acquireNextFrame,
    destroySwapchain,
    reconfigureSwapchain,
    presentWithWaits,
    presentEmpty,
    swapchainOffscreen,
    images,
    views,
  } = ctx;

  // ---- the answer is not available on the frame that asked ----------------
  // The whole shape of this seam. `replay` returns having *started* the work;
  // the browser answers on its own schedule, and the sequence number is what
  // lets the reply arrive whenever that turns out to be.
  {
    const gpu = stubGpu(async () =>
      stubAdapter({ vendor: 'crcbl', device: 'stub', description: 'a stub' })
    );
    const replayer = new Replayer({ gpu });
    replayer.replay(frameOf(enumerate, 7n));
    check(
      gpu.calls === 0 && !replayer.hasReplies && replayer.inFlight === 1,
      `replay returns without an answer (calls ${gpu.calls}, queued ${replayer.hasReplies}, in flight ${replayer.inFlight})`
    );

    await settle();
    check(
      gpu.calls === 1 && replayer.hasReplies && replayer.inFlight === 0,
      `the answer lands later (calls ${gpu.calls}, queued ${replayer.hasReplies}, in flight ${replayer.inFlight})`
    );
    checkEqual(
      replayer.replies,
      expectedReplies((replies) =>
        replies.adapter(
          7n,
          halAdapterInfoFor(
            stubAdapter({
              vendor: 'crcbl',
              device: 'stub',
              description: 'a stub',
            })
          )
        )
      ),
      'the reply is an Adapter naming the command that asked, id 0, every info field joined'
    );
  }

  // ---- the sequence is positional, and 64-bit ------------------------------
  // Nothing per command is on the wire: the nth command's number is the
  // buffer's base plus n. A base past 2^53 is where a replayer that did that
  // arithmetic in `Number` stops being exact — and stops in a way that still
  // looks like a plausible sequence.
  {
    const base = 9_007_199_254_740_993n; // 2^53 + 1
    const gpu = stubGpu(async () => stubAdapter({ device: 'positional' }));
    const replayer = new Replayer({ gpu });
    replayer.replay({ baseSequence: base, commands: [enumerate] });
    await settle();
    checkEqual(
      replayer.replies,
      expectedReplies((replies) =>
        replies.adapter(
          base,
          halAdapterInfoFor(stubAdapter({ device: 'positional' }))
        )
      ),
      'a command at base + 0 is answered with exactly that number, past 2^53'
    );
  }

  // ---- an adapter that will not name itself is still an adapter -----------
  {
    const gpu = stubGpu(async () => stubAdapter({}));
    const replayer = new Replayer({ gpu });
    replayer.replay(frameOf(enumerate, 4n));
    await settle();
    checkEqual(
      replayer.replies,
      expectedReplies((replies) =>
        replies.adapter(4n, halAdapterInfoFor(stubAdapter({})))
      ),
      'an adapter with no info is granted with an empty name rather than refused'
    );
  }

  // ---- every way of getting no adapter still answers ----------------------
  {
    const gpu = stubGpu(async () => null);
    const replayer = new Replayer({ gpu });
    replayer.replay(frameOf(enumerate, 5n));
    await settle();
    checkEqual(
      replayer.replies,
      expectedReplies((replies) => replies.noAdapter(5n, NO_ADAPTER_REASON)),
      'a promise resolving null is a NoAdapter with a reason a person can read'
    );
  }
  {
    const gpu = stubGpu(async () => {
      throw new Error('the GPU process is gone');
    });
    const replayer = new Replayer({ gpu });
    replayer.replay(frameOf(enumerate, 6n));
    await settle();
    checkEqual(
      replayer.replies,
      expectedReplies((replies) =>
        replies.noAdapter(6n, 'Error: the GPU process is gone')
      ),
      'a rejected promise is a NoAdapter carrying what it threw'
    );
  }
  {
    // No `gpu` at all — a browser without WebGPU, where the property is simply
    // absent. Nothing may be silent here: wasm has registered a wait.
    const replayer = new Replayer({ gpu: undefined });
    replayer.replay(frameOf(enumerate, 8n));
    await settle();
    check(
      replayer.hasReplies,
      'a browser with no navigator.gpu is answered rather than left waiting'
    );
  }
  {
    // A reason past the writer's cap would throw *inside a promise callback*,
    // where the throw becomes an unhandled rejection and the reply is simply
    // never queued. Truncation is the guard, and this is what holds it.
    const shout = 'x'.repeat(4 * 1024 * 1024);
    const gpu = stubGpu(async () => {
      throw new Error(shout);
    });
    const replayer = new Replayer({ gpu });
    replayer.replay(frameOf(enumerate, 9n));
    await settle();
    checkEqual(
      replayer.replies,
      expectedReplies((replies) =>
        replies.noAdapter(9n, `Error: ${shout}`.slice(0, MAX_REASON_CHARS))
      ),
      'a reason past the cap is truncated rather than dropping the reply'
    );
  }

  // ---- replies accumulate across frames -----------------------------------
  // One writer for the life of the page: two enumerations started on different
  // frames land in one buffer, and `clear` is what empties it — after wasm has
  // taken them, never before.
  {
    const gpu = stubGpu(async () => stubAdapter({ device: 'both' }));
    const replayer = new Replayer({ gpu });
    replayer.replay(frameOf(enumerate, 1n));
    await settle();
    replayer.replay(frameOf(enumerate, 2n));
    await settle();
    checkEqual(
      replayer.replies,
      expectedReplies((replies) => {
        replies.adapter(1n, halAdapterInfoFor(stubAdapter({ device: 'both' })));
        replies.adapter(2n, halAdapterInfoFor(stubAdapter({ device: 'both' })));
      }),
      'two frames of answers share one buffer, in the order they settled'
    );
    replayer.clear();
    check(
      !replayer.hasReplies && replayer.replies.length === 10,
      `clear leaves a header and nothing else (${replayer.replies.length} bytes)`
    );
  }

  // ---- a command with no implementation says so, loudly -------------------
  // Skipping it would be a draw that never happened and a frame that renders
  // almost right. Every command in the corpus that is not the one this slice
  // implements has to throw, and the error has to name the sequence — the
  // number wasm's own error attribution is keyed on.
  //
  // THE CORPUS NOW HAS NO UNIMPLEMENTED COMMAND, so the sweep below iterates
  // nothing and would pass against a replayer that had lost the `default` arm
  // altogether. The synthetic name driven first is what keeps that path under
  // test; the sweep stays because it re-arms itself the moment a later slice
  // puts a command on the wire ahead of its replay arm.
  {
    const replayer = new Replayer({ gpu: stubGpu(async () => null) });
    let thrown = null;
    try {
      replayer.replay(frameOf({ name: 'NoSuchCommand' }, 4242n));
    } catch (error) {
      thrown = error;
    }
    check(
      thrown instanceof ReplayError &&
        thrown.command === 'NoSuchCommand' &&
        thrown.sequence === 4242n,
      `a command no arm handles throws a ReplayError naming it and its sequence (${String(thrown)})`
    );
  }
  {
    const replayer = new Replayer({ gpu: stubGpu(async () => null) });
    /** @type {string[]} */
    const wrong = [];
    const implemented = [
      'EnumerateAdapters',
      'RequestDevice',
      'CreateSurface',
      'CreateOffscreenSurface',
      'DestroySurface',
      'SurfaceCaps',
      'CreateBuffer',
      'DestroyBuffer',
      'CreateImage',
      'DestroyImage',
      'CreateImageView',
      'DestroyImageView',
      'CreateSampler',
      'DestroySampler',
      'CreateBindGroupLayout',
      'DestroyBindGroupLayout',
      'CreateBindGroup',
      'DestroyBindGroup',
      'CreateShaderModule',
      'DestroyShaderModule',
      'CreatePipelineLayout',
      'DestroyPipelineLayout',
      'CreateComputePipeline',
      'DestroyComputePipeline',
      'CreateGraphicsPipeline',
      'DestroyGraphicsPipeline',
      // The readback path and the draw arms. Each records or answers rather than
      // throwing; the ones that cannot proceed (a pass with no encoder, a bind
      // or draw with no pass open, a poll of a readback nothing requested) route
      // to the error queue, which is not a throw. `PushConstants` is refused on
      // the error queue too — WebGPU has none — rather than thrown.
      // `PipelineBarrier` is the documented no-op: recognised, and it neither
      // throws nor touches the encoder, error queue, or device — its own gate
      // below observes that.
      'CreateCommandEncoder',
      // The three debug ops `Features::DEBUG_MARKERS` promises. Each records
      // onto whichever scope is open — encoder, render pass or compute pass —
      // and a stray one (no encoder open, a pop with no region) routes to the
      // error queue rather than throwing.
      'BeginDebugLabel',
      'EndDebugLabel',
      'InsertDebugMarker',
      'BeginRenderPass',
      'EndRenderPass',
      'BindGraphicsPipeline',
      'BindGroup',
      'PushConstants',
      'SetViewport',
      'SetScissor',
      'SetStencilReference',
      'BindIndexBuffer',
      'Draw',
      'DrawIndexed',
      'DrawIndirect',
      'DrawIndexedIndirect',
      'BeginComputePass',
      'EndComputePass',
      'BindComputePipeline',
      'Dispatch',
      'DispatchIndirect',
      'CopyImageToBuffer',
      'CopyBufferToBuffer',
      'CopyBufferToImage',
      'CopyImageToImage',
      'ClearBuffer',
      'WriteBuffer',
      'PipelineBarrier',
      'Finish',
      'Submit',
      'RequestReadback',
      'PollReadback',
      // Answered whatever state the replayer is in, and with an empty list when
      // there is nothing to report — including on a replayer with no device,
      // which is what this sweep hands it. An unanswered `TakeError` is a
      // sequence wasm waits on for ever.
      'TakeError',
      'DestroyReadback',
      'DestroyCommandBuffer',
      // The query spine. `CreateQuerySet` refuses every kind but `Occlusion` on
      // the error queue, `ResetQuerySet` is the documented no-op that WebGPU has
      // no call for, `ResolveQuerySet` records on the encoder, and `QueryResults`
      // answers — with an empty list and a named reason when it cannot serve the
      // read, because a sequence nobody answers is one wasm waits on for ever.
      'CreateQuerySet',
      'DestroyQuerySet',
      'ResetQuerySet',
      'ResolveQuerySet',
      'QueryResults',
      // The presentation family. CreateSwapchain configures, AcquireNextFrame
      // acquires, DestroySwapchain unconfigures, ReconfigureSwapchain re-configures
      // in place; Present is the documented no-op that neither throws nor touches
      // the encoder or device (its own gate below observes that), and a non-empty
      // `waits` routes to the error queue.
      'CreateSwapchain',
      'AcquireNextFrame',
      'Present',
      'DestroySwapchain',
      'ReconfigureSwapchain',
    ];
    for (const [index, command] of commands.entries()) {
      if (implemented.includes(command.name)) continue;
      let thrown = null;
      try {
        replayer.replay(frameOf(command, BigInt(index)));
      } catch (error) {
        thrown = error;
      }
      if (
        !(thrown instanceof ReplayError) ||
        thrown.command !== command.name ||
        thrown.sequence !== BigInt(index)
      ) {
        wrong.push(`${command.name} at ${index}: ${String(thrown)}`);
      }
    }
    const unimplemented = commands.filter(
      (command) => !implemented.includes(command.name)
    ).length;
    check(
      wrong.length === 0,
      wrong[0] ??
        `every command this slice cannot replay throws a ReplayError naming it and its sequence (${unimplemented} of them in the corpus)`
    );
  }

  // ---- the device request --------------------------------------------------
  //
  // The second call that makes the round trip, and the first that has a
  // descriptor to get wrong. Four things are checked here and nowhere else: the
  // reply carries the **device's** capabilities rather than its adapter's, the
  // `requiredFeatures` list handed to WebGPU is the inverse of the mapping the
  // adapter direction uses, every refusal still answers, and a refusal carries
  // the bits that caused it.
  {
    // The answer is not available on the frame that asked, exactly as an
    // enumeration's is not.
    const adapter = openingAdapter();
    const replayer = new Replayer({ gpu: stubGpu(async () => adapter) });
    replayer.replay(frameOf(enumerate, 0n));
    await settle();
    replayer.clear();
    replayer.replay(frameOf(requestDevice, 4n));
    check(
      adapter.requests.length === 0 &&
        !replayer.hasReplies &&
        replayer.inFlight === 1,
      `replay returns without a device (asked ${adapter.requests.length}, queued ${replayer.hasReplies}, in flight ${replayer.inFlight})`
    );
    await settle();
    check(
      adapter.requests.length === 1 &&
        replayer.hasReplies &&
        replayer.inFlight === 0,
      `the device lands later (asked ${adapter.requests.length}, queued ${replayer.hasReplies}, in flight ${replayer.inFlight})`
    );
  }
  {
    // **The capabilities are the device's own.** The adapter here has four
    // mapped features and `stubLimits`'s ceilings; the device it opens has one
    // feature and `deviceLimits`'s numbers, and every one of them differs.
    const device = stubDevice(['timestamp-query']);
    const adapter = openingAdapter({
      features: [
        'depth-clip-control',
        'texture-compression-bc',
        'timestamp-query',
        'indirect-first-instance',
      ],
      device,
    });
    const replayer = await openDevice(adapter, requestDevice, 4n);
    checkEqual(
      replayer.replies,
      expectedReplies((replies) =>
        replies.device(4n, halDeviceCapsFor(device))
      ),
      'the reply is a Device naming the command that asked'
    );

    // …and what that record actually holds, **read back out of the buffer**
    // rather than recomputed. A check that called `halDeviceCapsFor` again
    // would agree with the replayer whichever object the replayer had passed
    // it, which is exactly the mistake this section exists to catch. CORE is
    // the four flags core WebGPU grants; `timestamp-query` is bit 5 and is the
    // only optional one this *device* has.
    const CORE = (1n << 8n) | (1n << 7n) | (1n << 14n) | (1n << 18n);
    const sent = decodeOneReply(replayer.replies);
    checkEqual(
      sent.features,
      CORE | (1n << 5n),
      "the feature word that crossed is the device's own, not the adapter's"
    );
    checkEqual(
      sent.maxImage2d,
      201,
      "the limit that crossed is the device's own, not the adapter's"
    );
    check(
      halFeaturesFor(adapter) !== sent.features &&
        halLimitsFor(adapter).maxImage2d !== sent.maxImage2d,
      'the adapter and the device disagree, so a copy of either would be visible'
    );
    check(
      replayer.device === device,
      'the replayer holds the device it reported, so nothing may collect it'
    );
  }
  {
    // **The descriptor WebGPU is handed.** The fixture's request asks for every
    // optional feature the seam has; only the mapped names this adapter
    // actually reports may reach `requiredFeatures`, because `requestDevice`
    // fails the whole request over one it lacks — which would turn "optional"
    // into fatal.
    const adapter = openingAdapter({
      features: ['timestamp-query', 'texture-compression-bc'],
    });
    await openDevice(adapter, requestDevice, 4n);
    const asked = adapter.requests[0] ?? {};
    checkEqual(
      [...(asked.requiredFeatures ?? [])].sort(),
      ['texture-compression-bc', 'timestamp-query'],
      'only the optional features this adapter has are asked for'
    );
    // **The limits asked for are the adapter's own ceilings, every member of
    // them.** The specification's defaults allow eight storage buffers per
    // shader stage and `crcbl-render`'s draw-argument pass binds fourteen in one
    // compute layout, so a device opened without a `requiredLimits` is one whose
    // every bind group layout, pipeline and draw behind that pass is refused —
    // which is a device that renders nothing at all rather than a slower one.
    // Compared against `stubLimits` written out rather than against
    // `requiredLimitsFor`, which would agree with the replayer whatever it did.
    checkEqual(
      asked.requiredLimits,
      stubLimits(),
      "the device is asked for the adapter's own ceilings, member for member"
    );
    check(
      asked.requiredLimits?.maxStorageBuffersPerShaderStage === 118,
      'including the per-stage storage-buffer count, which is the one the ' +
        'forward path needs raised and the one the seam cannot express'
    );
    check(
      !('label' in asked),
      'a descriptor with no label passes none rather than an empty one'
    );
  }
  {
    // A label that *is* present crosses, and lands on the descriptor.
    const adapter = openingAdapter();
    await openDevice(
      adapter,
      { ...requestDevice, label: 'engine', optionalFeatures: 0n },
      4n
    );
    checkEqual(
      adapter.requests[0]?.label,
      'engine',
      "the descriptor's label reaches requestDevice"
    );
  }
  {
    // **A required feature with no WebGPU name at all.** `TIMELINE_SEMAPHORE`
    // is bit 9, WebGPU has no semaphores, and this is the case that must fail
    // loudly rather than open a device without it — which is what dropping the
    // bit from the list would do.
    const adapter = openingAdapter();
    const replayer = await openDevice(
      adapter,
      { ...requestDevice, requiredFeatures: 1n << 9n },
      6n
    );
    check(
      adapter.requests.length === 0,
      'the browser is never asked for a feature it cannot express'
    );
    const answered = decodeOneReply(replayer.replies);
    check(
      answered?.tag === 'DeviceFailed' && answered.unsupported === 1n << 9n,
      `the refusal names the bits that caused it (${shown(answered)})`
    );
    check(
      String(answered?.reason).includes('bit 9'),
      `and says which flag, in a message a person can act on (${answered?.reason})`
    );
  }
  {
    // **A required feature the browser does not have.** The name exists —
    // `timestamp-query` — and this adapter simply does not report it. Refused
    // here rather than handed to `requestDevice`, which would reject with a
    // message that names no seam flag at all.
    const adapter = openingAdapter({ features: [] });
    const replayer = await openDevice(
      adapter,
      { ...requestDevice, requiredFeatures: 1n << 5n },
      7n
    );
    check(
      adapter.requests.length === 0,
      'a required feature the adapter lacks is refused before the request'
    );
    const answered = decodeOneReply(replayer.replies);
    check(
      answered?.tag === 'DeviceFailed' && answered.unsupported === 1n << 5n,
      `the refusal carries the same shape as an unmappable one (${shown(answered)})`
    );
  }
  {
    // A rejected `requestDevice`. The browser was asked and said no, so the
    // reason is the browser's and there is no feature gap to report.
    const adapter = openingAdapter({
      refuse: new Error('device creation failed'),
    });
    const replayer = await openDevice(
      adapter,
      { ...requestDevice, optionalFeatures: 0n },
      8n
    );
    const answered = decodeOneReply(replayer.replies);
    check(
      answered?.tag === 'DeviceFailed' &&
        answered.unsupported === 0n &&
        String(answered.reason).includes('device creation failed'),
      `a rejected requestDevice is answered rather than dropped (${shown(answered)})`
    );
  }
  {
    // A reason past the writer's cap would throw inside a promise callback and
    // strand the command; truncation is the guard here as it is for an adapter.
    const adapter = openingAdapter({
      refuse: new Error('x'.repeat(4 * 1024 * 1024)),
    });
    const replayer = await openDevice(
      adapter,
      { ...requestDevice, optionalFeatures: 0n },
      9n
    );
    const answered = decodeOneReply(replayer.replies);
    check(
      answered?.tag === 'DeviceFailed' &&
        String(answered.reason).length === MAX_REASON_CHARS,
      `a reason past the cap is truncated rather than dropping the reply (${String(answered?.reason).length} chars)`
    );
  }
  {
    // A device request with no enumeration behind it. The id is a position in a
    // list this replayer never answered with, so there is nothing to open — and
    // it still has to answer, because wasm is waiting on that sequence.
    const replayer = new Replayer({
      gpu: stubGpu(async () => openingAdapter()),
    });
    replayer.replay(frameOf(requestDevice, 3n));
    await settle();
    const answered = decodeOneReply(replayer.replies);
    check(
      answered?.tag === 'DeviceFailed' &&
        String(answered.reason).includes('no adapter 0'),
      `an unenumerated adapter is refused and answered (${shown(answered)})`
    );
  }
  {
    // The fixture's *other* request: adapter 3, and a `compatible_surface`. The
    // surface is *dropped*, not refused — WebGPU has no surface-specific device,
    // so the field is a carried-over Vulkan-ism with no WebGPU meaning, and the
    // real engine passes the surface it just created. Refusing over it would
    // fail device-open under the engine; ignoring it opens the same device the
    // caller would get by omitting it. So the request reaches the browser and
    // the device opens.
    const withSurface = commands.find(
      (command) =>
        command.name === 'RequestDevice' && command.compatibleSurface !== null
    );
    check(
      withSurface !== undefined,
      'the committed stream carries a RequestDevice naming a surface'
    );
    // Features zeroed so this isolates the surface: the fixture's request also
    // names a required feature the bare stub adapter lacks, and feature refusal
    // has its own checks above. What is under test here is that the surface no
    // longer stops the request short of the browser.
    const adapter = openingAdapter();
    const replayer = await openDevice(
      adapter,
      {
        ...withSurface,
        adapter: 0,
        requiredFeatures: 0n,
        optionalFeatures: 0n,
      },
      5n
    );
    check(
      adapter.requests.length === 1,
      `a request naming a surface still reaches the browser — the surface is dropped, not refused (${adapter.requests.length} requests)`
    );
    const answered = decodeOneReply(replayer.replies);
    check(
      answered?.tag === 'Device',
      `a compatible_surface is dropped and the device opens (${shown(answered)})`
    );
  }

  // ---- the surface pair ----------------------------------------------------
  //
  // Neither command has a reply, so every check here reads what the replayer
  // *holds* rather than what it queued. The command and the canvas key are the
  // fixture's, so the id being resolved is the `u32` the Rust encoder wrote.
  {
    // Two canvases, and the one the command names is deliberately not the first
    // the registry offers: a replayer that ignored `canvasId` and took whatever
    // came to hand would pass a one-canvas check and has to fail this one.
    const other = stubCanvas('registered-first');
    const wanted = stubCanvas('the-one-named');
    const canvases = new Map([
      [createSurface.canvasId + 1, other],
      [createSurface.canvasId, wanted],
    ]);
    const replayer = new Replayer({ gpu: stubGpu(async () => null), canvases });
    replayer.replay(frameOf(createSurface, 2n));
    const held = replayer.surfaces.get(createSurface.surface);
    check(
      held === wanted.context && other.asked.length === 0,
      `CreateSurface holds the context of the canvas its id named (${held?.label ?? 'nothing'},` +
        ` and the other canvas was asked ${other.asked.length} times)`
    );
    checkEqual(
      wanted.asked,
      ['webgpu'],
      'and asks that canvas for the webgpu context specifically'
    );
    // **The check that catches the plausible wrong version.** `configure` needs
    // a `GPUDevice` and this command may legitimately run before one exists, so
    // configuring belongs to swapchain creation and not here.
    check(
      wanted.context.configures === 0,
      `and does not configure it, which is the swapchain's call (${wanted.context.configures} configures)`
    );
    check(
      !replayer.hasReplies && replayer.inFlight === 0,
      `a surface command queues no reply and starts nothing (queued ${replayer.hasReplies}, in flight ${replayer.inFlight})`
    );
  }
  {
    // **A destroy of an empty slot.** `crcbl-render` destroys the handle it
    // pre-allocated even when the creation it belonged to failed, so an id
    // nothing here ever created is a legal stream op and not corruption. The
    // fixture's own destroy names a different handle from its create, so this
    // is that command replayed exactly as it was written.
    const replayer = new Replayer({ gpu: stubGpu(async () => null) });
    let thrown = null;
    try {
      replayer.replay(frameOf(destroySurface, 3n));
    } catch (error) {
      thrown = error;
    }
    check(
      thrown === null && replayer.surfaces.size === 0,
      `DestroySurface for a handle nothing created is a no-op (${String(thrown)})`
    );
  }
  {
    // …and one for a live handle lets go of it. The destroy is the fixture's
    // with the create's handle put in, because the two the fixture carries name
    // different surfaces on purpose.
    const canvas = stubCanvas('released');
    const replayer = new Replayer({
      gpu: stubGpu(async () => null),
      canvases: new Map([[createSurface.canvasId, canvas]]),
    });
    replayer.replay(frameOf(createSurface, 4n));
    const held =
      replayer.surfaces.get(createSurface.surface) === canvas.context;
    replayer.replay(
      frameOf({ ...destroySurface, surface: createSurface.surface }, 5n)
    );
    const still = replayer.surfaces.get(createSurface.surface) !== undefined;
    check(
      held && !still,
      `DestroySurface releases the context its handle held (held ${held}, still there ${still})`
    );
  }
  {
    // **A canvas key the page does not have.** There is no reply on this
    // channel for a `create_surface`, so nothing can be told about it — and the
    // two quiet options are worse than a throw: carrying on leaves wasm holding
    // a handle with no context behind it, and inventing a reply would name a
    // sequence nothing is waiting on. The registry here is the default one, a
    // `Replayer` constructed with no canvases at all.
    const replayer = new Replayer({ gpu: stubGpu(async () => null) });
    let thrown = null;
    try {
      replayer.replay(frameOf(createSurface, 6n));
    } catch (error) {
      thrown = error;
    }
    check(
      thrown instanceof SurfaceError &&
        thrown.kind === 'NoSuchCanvas' &&
        thrown.canvasId === createSurface.canvasId &&
        thrown.sequence === 6n &&
        String(thrown.message).includes(String(createSurface.canvasId)),
      `an unregistered canvas id throws, naming the id and the sequence (${String(thrown)})`
    );
    check(
      replayer.surfaces.size === 0,
      `and no surface is recorded for it (${replayer.surfaces.size} held)`
    );
  }
  {
    // **A canvas that gives up no context.** A browser without WebGPU, or a
    // canvas something already took for a `2d` context: `getContext` answers
    // `null`, which is a failure of the same kind and is refused the same way.
    const canvas = stubCanvas('already-2d', { grants: false });
    const replayer = new Replayer({
      gpu: stubGpu(async () => null),
      canvases: new Map([[createSurface.canvasId, canvas]]),
    });
    let thrown = null;
    try {
      replayer.replay(frameOf(createSurface, 7n));
    } catch (error) {
      thrown = error;
    }
    check(
      thrown instanceof SurfaceError &&
        thrown.kind === 'NoCanvasContext' &&
        thrown.canvasId === createSurface.canvasId &&
        replayer.surfaces.size === 0,
      `a canvas with no webgpu context throws rather than recording nothing quietly (${String(thrown)})`
    );
  }

  // ---- the presentation family --------------------------------------------
  //
  // Swapchain creation on WebGPU is a canvas `configure`, acquire is a
  // `getCurrentTexture`, present is a no-op the browser composites on rAF, and
  // destroy is an `unconfigure`. None makes a round trip, so every check reads
  // what the replayer *did* to the fake context rather than what it queued. The
  // commands and their descriptor fields are the fixture's, so the format,
  // extent, image count, present mode and composite alpha are the `u32`s and enum
  // codes the Rust encoder wrote.
  //
  // A replayer with a device open, a canvas registered, and the fixture's surface
  // created on it — everything a swapchain needs and no more.
  const readyWithSurface = async ({ device = stubDevice() } = {}) => {
    const canvas = stubCanvas('present');
    const adapter = openingAdapter({ device });
    const replayer = new Replayer({
      gpu: stubGpu(async () => adapter),
      canvases: new Map([[createSurface.canvasId, canvas]]),
    });
    replayer.replay(frameOf(FROM_FIXTURE.enumerate, 0n));
    await settle();
    replayer.clear();
    replayer.replay(frameOf(FROM_FIXTURE.requestDevice, 1n));
    await settle();
    replayer.clear();
    replayer.replay(frameOf(createSurface, 2n));
    return { replayer, canvas, device };
  };
  // The swapchain command with its surface put onto the one this surface created,
  // since the fixture's two name different handles on purpose.
  const swapchainOnSurface = {
    ...createSwapchain,
    surface: createSurface.surface,
  };
  {
    // **CreateSwapchain configures the canvas.** The alpha mode is the fixture's
    // `PreMultiplied` and the usage is the load-bearing
    // `RENDER_ATTACHMENT | COPY_SRC` — the superset that lets an acquired frame
    // be copied from. `imageCount` and `presentMode` are carried and dropped, so
    // `configure` is handed neither.
    //
    // **AND THE FORMAT IS THE FIXTURE'S `Bgra8UnormSrgb` SPLIT IN TWO**, which is
    // what keeps the browser build from being dark. `GPUCanvasConfiguration.format`
    // refuses an `-srgb` format outright, so the canvas is configured with the
    // base `bgra8unorm` and the counterpart is named in `viewFormats` — the
    // permission the acquire needs to view the frame through the format the
    // engine asked for. Red both ways: passing `bgra8unorm-srgb` through is a
    // canvas a real browser refuses, and configuring the base with an empty
    // `viewFormats` is a frame that can only be viewed linear, which skips the
    // sRGB encode every pass above the seam leaves to the hardware.
    const { replayer, canvas, device } = await readyWithSurface();
    replayer.replay(frameOf(swapchainOnSurface, 3n));
    const configured = canvas.context.configured;
    check(
      canvas.context.configures === 1 &&
        configured?.device === device &&
        configured?.format === 'bgra8unorm' &&
        configured?.alphaMode === 'premultiplied' &&
        configured?.usage === (0x10 | 0x01),
      `CreateSwapchain configures the canvas with the open device, the base of the mapped format, RENDER_ATTACHMENT|COPY_SRC and mapped alphaMode (${JSON.stringify({ configures: canvas.context.configures, format: configured?.format, alphaMode: configured?.alphaMode, usage: configured?.usage })})`
    );
    checkEqual(
      configured?.viewFormats,
      ['bgra8unorm-srgb'],
      'and names the sRGB counterpart in viewFormats, which is the permission the acquired frame is viewed through'
    );
    check(
      replayer.swapchains.get(createSwapchain.swapchain)?.context ===
        canvas.context &&
        replayer.swapchains.get(createSwapchain.swapchain)?.format ===
          'bgra8unorm-srgb' &&
        replayer.takeError() === null,
      `and files the context and the format the caller asked for under the swapchain handle with no error (${replayer.swapchains.size} held, format ${replayer.swapchains.get(createSwapchain.swapchain)?.format})`
    );
  }
  {
    // **AcquireNextFrame acquires and binds.** `getCurrentTexture` is called once,
    // and the texture and its view are filed under the acquire's image and view
    // handles — a later `CopyImageToBuffer` resolves them, which is what makes
    // the binding load-bearing rather than bookkeeping.
    const { replayer, canvas } = await readyWithSurface();
    replayer.replay(frameOf(swapchainOnSurface, 3n));
    replayer.replay(
      frameOf({ ...acquireNextFrame, swapchain: createSwapchain.swapchain }, 4n)
    );
    check(
      canvas.context.acquires === 1 &&
        replayer.images.get(acquireNextFrame.image) === canvas.context.frame &&
        replayer.imageViews.get(acquireNextFrame.view)?.of ===
          canvas.context.frame &&
        replayer.takeError() === null,
      `AcquireNextFrame calls getCurrentTexture once and binds the acquired image and view (${canvas.context.acquires} acquires, image ${replayer.images.get(acquireNextFrame.image) === canvas.context.frame})`
    );
    // **And the view is created in the swapchain's own format, not defaulted.**
    // A canvas is configured with a linear base format, so a defaulted view is
    // linear and the sRGB encode never happens — the frame reaches the compositor
    // a whole transfer function too dark, with no error anywhere to say so. The
    // `viewFormats` check above is only half of the fix; this is the half that
    // uses it.
    check(
      canvas.context.frame.views.length === 1 &&
        canvas.context.frame.views[0]?.format === 'bgra8unorm-srgb',
      `and creates that view in the swapchain's format rather than defaulting it (${JSON.stringify(canvas.context.frame.views)})`
    );
  }
  {
    // **Present with empty waits is a no-op.** It calls nothing and queues no
    // error — the browser composites the configured canvas on its own rAF.
    const { replayer, canvas } = await readyWithSurface();
    replayer.replay(frameOf(swapchainOnSurface, 3n));
    let thrown = null;
    try {
      replayer.replay(
        frameOf({ ...presentEmpty, swapchain: createSwapchain.swapchain }, 4n)
      );
    } catch (error) {
      thrown = error;
    }
    check(
      thrown === null &&
        replayer.takeError() === null &&
        !replayer.hasReplies &&
        canvas.context.unconfigures === 0,
      `Present with empty waits touches nothing and queues no error (${String(thrown)})`
    );
  }
  {
    // **Present with a non-empty waits is refused by name.** WebGPU has no
    // semaphores, so a wait cannot be satisfied and dropping it silently would be
    // a synchronisation bug — the fixture's first Present carries one wait.
    const { replayer } = await readyWithSurface();
    replayer.replay(frameOf(swapchainOnSurface, 3n));
    replayer.replay(
      frameOf({ ...presentWithWaits, swapchain: createSwapchain.swapchain }, 4n)
    );
    const reason = replayer.takeError();
    check(
      String(reason).includes('wait') && String(reason).includes('semaphore'),
      `Present with a non-empty waits is refused and says why (${JSON.stringify(reason)})`
    );
  }
  {
    // **DestroySwapchain unconfigures.** The counterpart of the configure, and a
    // destroy of nothing live is a no-op.
    const { replayer, canvas } = await readyWithSurface();
    replayer.replay(frameOf(swapchainOnSurface, 3n));
    replayer.replay(
      frameOf({ ...destroySwapchain, swapchain: createSwapchain.swapchain }, 4n)
    );
    check(
      canvas.context.unconfigures === 1 &&
        replayer.swapchains.size === 0 &&
        replayer.takeError() === null,
      `DestroySwapchain unconfigures the context and releases the handle (${canvas.context.unconfigures} unconfigures, ${replayer.swapchains.size} held)`
    );
  }
  {
    // **A swapchain naming an unresolvable surface goes to the error queue.** The
    // fixture's own CreateSwapchain names a surface handle this replayer never
    // created — an ordering bug on the far side, refused rather than thrown.
    const { replayer } = await readyWithSurface();
    replayer.replay(frameOf(createSwapchain, 3n));
    const reason = replayer.takeError();
    check(
      replayer.swapchains.size === 0 && String(reason).includes('surface'),
      `CreateSwapchain with no live surface is refused and named (${JSON.stringify(reason)})`
    );
  }
  {
    // **An acquire naming an unconfigured swapchain goes to the error queue** for
    // the same reason.
    const { replayer } = await readyWithSurface();
    replayer.replay(frameOf(acquireNextFrame, 3n));
    const reason = replayer.takeError();
    check(
      replayer.images.size === 0 && String(reason).includes('swapchain'),
      `AcquireNextFrame with no configured swapchain is refused and named (${JSON.stringify(reason)})`
    );
  }
  {
    // **ReconfigureSwapchain re-configures in place.** The swapchain is created
    // (configure #1, the fixture's `bgra8unorm-srgb`), then reconfigured on the
    // SAME handle with the fixture reconfigure's DIFFERENT format (`rgba8unorm`):
    // a second `configure`, still `RENDER_ATTACHMENT | COPY_SRC`, and the stored
    // format updated so a later acquire or copy sees the new one. The reconfigure
    // reaches the existing context, so its own surface field is irrelevant — what
    // makes it load-bearing is that `configure` runs twice and the stored format
    // changes.
    const { replayer, canvas, device } = await readyWithSurface();
    replayer.replay(frameOf(swapchainOnSurface, 3n));
    replayer.replay(
      frameOf(
        { ...reconfigureSwapchain, swapchain: createSwapchain.swapchain },
        4n
      )
    );
    const configured = canvas.context.configured;
    check(
      canvas.context.configures === 2 &&
        configured?.device === device &&
        configured?.format === 'rgba8unorm' &&
        configured?.usage === (0x10 | 0x01) &&
        replayer.swapchains.get(createSwapchain.swapchain)?.format ===
          'rgba8unorm' &&
        replayer.takeError() === null,
      `ReconfigureSwapchain configures a second time with the new format and RENDER_ATTACHMENT|COPY_SRC, updating the stored format (${JSON.stringify({ configures: canvas.context.configures, format: configured?.format, stored: replayer.swapchains.get(createSwapchain.swapchain)?.format })})`
    );
  }
  {
    // **ReconfigureSwapchain naming no configured swapchain goes to the error
    // queue.** The fixture's own reconfigure names a swapchain this replayer never
    // configured — an ordering bug on the far side, refused rather than thrown,
    // exactly as the acquire above is.
    const { replayer } = await readyWithSurface();
    replayer.replay(frameOf(reconfigureSwapchain, 3n));
    const reason = replayer.takeError();
    check(
      replayer.swapchains.size === 0 && String(reason).includes('swapchain'),
      `ReconfigureSwapchain with no configured swapchain is refused and named (${JSON.stringify(reason)})`
    );
  }

  // ---- the offscreen ring -------------------------------------------------
  //
  // The other half of the presentation family, and the half no canvas
  // constrains: an offscreen surface has no `GPUCanvasContext` to configure, so
  // a swapchain on one is `imageCount` `GPUTexture`s this replayer creates. Its
  // format is the DESCRIPTOR'S, and the checks below exist because substituting
  // `getPreferredCanvasFormat()` for it is a plausible thing to do and a silent
  // one: the two 8-bit canvas formats are both linear, so a ring built from one
  // renders a whole transfer function away from what the engine asked for, with
  // no error anywhere. The stub browser prefers `rgba8unorm` and the fixture's
  // swapchain asks for `bgra8unorm-srgb`, so the two cannot be confused.
  {
    // **The ring is the descriptor's format, extent and count.** `imageCount`
    // and `extent` are dropped on the canvas branch — a canvas owns its own
    // buffering and size — and load-bearing here, so all three are read off the
    // textures the replayer actually created.
    const { replayer, device } = await readyWithDevice();
    replayer.replay(frameOf(createOffscreenSurface, 2n));
    replayer.replay(frameOf(swapchainOffscreen, 3n));
    const ring = device.createdTextures;
    check(
      ring.length === createSwapchain.imageCount &&
        ring.every(
          (texture) =>
            texture.format === 'bgra8unorm-srgb' &&
            texture.usage === (0x10 | 0x01) &&
            texture.size[0] === createSwapchain.extent.width &&
            texture.size[1] === createSwapchain.extent.height
        ) &&
        replayer.swapchains.get(createSwapchain.swapchain)?.format ===
          'bgra8unorm-srgb' &&
        replayer.takeError() === null,
      `CreateSwapchain on an offscreen surface builds the descriptor's ring (${JSON.stringify({ textures: ring.length, want: createSwapchain.imageCount, formats: ring.map((texture) => texture.format), sizes: ring.map((texture) => texture.size) })})`
    );
  }
  {
    // **And it never asks the browser what a canvas prefers.** The check above
    // would already fail on a substituted format, but only while the fixture's
    // format and the stub's preference differ; this one holds whatever they are.
    const device = stubDevice();
    const gpu = stubGpu(async () => openingAdapter({ device }));
    const replayer = new Replayer({ gpu });
    replayer.replay(frameOf(FROM_FIXTURE.enumerate, 0n));
    await settle();
    replayer.replay(frameOf(FROM_FIXTURE.requestDevice, 1n));
    await settle();
    const asked = gpu.formatCalls;
    replayer.replay(frameOf(createOffscreenSurface, 2n));
    replayer.replay(frameOf(swapchainOffscreen, 3n));
    check(
      gpu.formatCalls === asked && device.createdTextures.length > 0,
      `an offscreen ring is built without consulting getPreferredCanvasFormat (${gpu.formatCalls - asked} calls, ${device.createdTextures.length} textures)`
    );
  }

  // ---- the handle table, which both pairs share ---------------------------
  //
  // A handle is `{ index, generation }` so that a stale one is detectable, and
  // this is the only place that fact is checked on its own rather than through a
  // command. What it is for: an index is reissued once the resource it named is
  // destroyed, so a table keyed on the index alone answers a *stale* handle with
  // whatever moved in — and a destroy carrying one would release a live
  // resource somebody else is using.
  {
    const table = new HandleTable();
    const live = handle(4, 2);
    const stale = handle(4, 1);
    const other = handle(5, 2);
    table.insert(live, 'the live one');
    check(
      table.get(live) === 'the live one' && table.size === 1,
      `a handle finds what was filed under it (${table.get(live)}, ${table.size} held)`
    );
    check(
      table.get(stale) === undefined,
      `a stale generation does not resolve to the live occupant (${table.get(stale)})`
    );
    check(
      table.get(other) === undefined,
      `and neither does another index (${table.get(other)})`
    );
    check(
      table.remove(stale) === undefined &&
        table.size === 1 &&
        table.get(live) === 'the live one',
      `removing a stale handle releases nothing (${table.size} held, ${table.get(live)})`
    );
    check(
      table.remove(other) === undefined && table.size === 1,
      `removing an empty slot releases nothing and does not throw (${table.size} held)`
    );
    checkEqual(
      [...table.entries()],
      [[4, 'the live one']],
      'entries names the index a value is filed under'
    );
    check(
      table.remove(live) === 'the live one' && table.size === 0,
      `removing the live handle hands the value back (${table.size} held)`
    );
    // **One table per resource kind, never one keyed on handle bits.** Every
    // HAL handle is the same eight bytes and the opcode is the only thing that
    // says which table an id indexes, so two kinds holding identical bits must
    // not see each other.
    const buffers = new HandleTable();
    const surfaces = new HandleTable();
    const same = handle(7, 3);
    buffers.insert(same, 'a buffer');
    surfaces.insert(same, 'a surface');
    check(
      buffers.get(same) === 'a buffer' && surfaces.get(same) === 'a surface',
      `two kinds may hold the same handle bits (${buffers.get(same)}, ${surfaces.get(same)})`
    );
    buffers.remove(same);
    check(
      surfaces.get(same) === 'a surface' && buffers.size === 0,
      `and destroying one leaves the other alone (${surfaces.get(same)})`
    );
  }
}
