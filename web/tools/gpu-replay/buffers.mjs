// Buffer creation/destruction, error queue & scopes, TakeError, readbacks, and BufferUsage mapping.

import {
  ReplayError,
  Replayer,
  webgpuBufferUsageFor,
} from '../../engine/gpu-replay.js';
import {
  ERROR_FILTERS,
  FROM_FIXTURE,
  frameOf,
  handle,
  readyWithDevice,
  settle,
  stubCanvas,
  stubDevice,
  stubGpu,
} from './stubs.mjs';
import {
  MAX_PENDING_ERRORS,
  MAX_DEVICE_ERRORS,
  GPU_BUFFER_USAGE,
  check,
  checkEqual,
  decodeOneReply,
  shown,
} from './harness.mjs';

/**
 * @param {object} ctx Shared fixture commands and helpers from `gpu-replay.mjs`.
 */
export async function runBuffers(ctx) {
  const {
    commands,
    requestDevice,
    createSurface,
    destroySurface,
    surfaceCaps,
    destroyBuffer,
    deviceLocalBuffer,
    hostUploadBuffer,
    hostReadbackBuffer,
    pollReadback,
    destroyReadback,
    readbackAfterSemaphore,
    readbackImmediate,
  } = ctx;

  // ---- the buffer pair -----------------------------------------------------
  //
  // The first commands that reach the *device* rather than the instance, and the
  // first with a descriptor whose translation loses something. Neither has a
  // reply — wasm allocated the handle and moved on — so what is checked is what
  // reached `createBuffer`, what the table holds afterwards, and, where the
  // creation could not happen, what went into the queue `Device::take_error`
  // will drain.
  {
    // **The descriptor WebGPU is handed.** Four seam fields become three: the
    // label passes through, the size narrows from a `u64` to a number, and
    // `usage` and `memory` are both folded into one `GPUBufferUsage` word.
    const { replayer, device } = await readyWithDevice();
    replayer.replay(frameOf(deviceLocalBuffer, 21n));
    checkEqual(
      device.created,
      [
        {
          label: 'instances',
          size: 4096,
          // COPY_DST (0x8) for TRANSFER_DST and STORAGE (0x80) for STORAGE.
          // `DeviceLocal` adds nothing, because a buffer with no mapping usage
          // is the one an implementation may place in device-local memory.
          usage: 0x88,
        },
      ],
      'a CreateBuffer reaches the device as one GPUBufferDescriptor'
    );
    const made = replayer.buffers.get(deviceLocalBuffer.buffer);
    check(
      made !== undefined && made.size === 4096 && made.usage === 0x88,
      `and the buffer is findable at its handle with the size and usage asked for (${made?.size} bytes, usage 0x${made?.usage?.toString(16)})`
    );
    check(
      replayer.buffers.get(
        handle(
          deviceLocalBuffer.buffer.index,
          deviceLocalBuffer.buffer.generation + 1
        )
      ) === undefined,
      'a lookup with a stale generation does not find the live occupant'
    );
    check(
      !replayer.hasReplies &&
        replayer.inFlight === 0 &&
        replayer.pendingErrors === 0 &&
        replayer.takeError() === null,
      `a buffer command queues no reply, starts nothing and reports no error (queued ${replayer.hasReplies}, in flight ${replayer.inFlight}, errors ${replayer.pendingErrors})`
    );
  }
  {
    // **Both other memory locations**, from the fixture's own descriptors. This
    // is the field WebGPU has nowhere to put — there is no heap to select — so
    // each row is a decision `gpu-replay.js` argues and this is what says which
    // decision it made.
    const { replayer, device } = await readyWithDevice();
    replayer.replay(frameOf(hostUploadBuffer, 22n));
    checkEqual(
      device.created,
      [
        {
          size: 1,
          // UNIFORM (0x40), plus the COPY_DST (0x8) `HostUpload` becomes:
          // WebGPU's MAP_WRITE may be combined with COPY_SRC and nothing else,
          // so a host-written uniform buffer cannot carry it, and
          // `queue.writeBuffer` — which is what `Device::write_buffer` is here
          // — needs COPY_DST instead.
          usage: 0x48,
        },
      ],
      'a HostUpload buffer is asked for as a copy destination, not as a mappable one'
    );
    check(
      !('label' in (device.created[0] ?? {})),
      `a descriptor with no label passes none rather than an empty one (${JSON.stringify(device.created[0]?.label)})`
    );
  }
  {
    // `HostReadback` is the one location WebGPU can express outright, and the
    // size is put back inside the safe range because the fixture's own is
    // `u64::MAX` — which is a refusal of its own, two checks below.
    const { replayer, device } = await readyWithDevice();
    replayer.replay(frameOf({ ...hostReadbackBuffer, size: 64n }, 23n));
    checkEqual(
      device.created,
      [
        {
          label: '',
          size: 64,
          // COPY_SRC (0x4) for TRANSFER_SRC, and MAP_READ (0x1), which is what
          // `mapAsync(GPUMapMode.READ)` needs at creation.
          usage: 0x05,
        },
      ],
      'a HostReadback buffer is asked for with MAP_READ, which is what a readback needs'
    );
    check(
      'label' in (device.created[0] ?? {}),
      'and an empty label is passed as one, because the seam distinguishes it from none'
    );
  }
  {
    // **A destroy releases the GPUBuffer as well as the slot.** Dropping the
    // reference alone would leave the allocation alive until the object was
    // collected, which is the whole reason this seam destroys explicitly.
    const { replayer } = await readyWithDevice();
    replayer.replay(frameOf(deviceLocalBuffer, 24n));
    const made = replayer.buffers.get(deviceLocalBuffer.buffer);
    replayer.replay(
      frameOf({ ...destroyBuffer, buffer: deviceLocalBuffer.buffer }, 25n)
    );
    check(
      made?.destroys === 1 &&
        replayer.buffers.get(deviceLocalBuffer.buffer) === undefined &&
        replayer.buffers.size === 0,
      `DestroyBuffer destroys the buffer and lets go of the slot (${made?.destroys} destroys, ${replayer.buffers.size} held)`
    );
  }
  {
    // **A destroy of an empty slot.** The fixture's own destroy names a handle
    // no create in it ever used, which is the legal stream op `crcbl-render`
    // produces when it destroys the handle it pre-allocated for a creation that
    // failed.
    const { replayer } = await readyWithDevice();
    let thrown = null;
    try {
      replayer.replay(frameOf(destroyBuffer, 26n));
    } catch (error) {
      thrown = error;
    }
    check(
      thrown === null && replayer.buffers.size === 0,
      `DestroyBuffer for a handle nothing created is a no-op (${String(thrown)})`
    );
  }
  {
    // **A DESTROY NAMING A STALE GENERATION RELEASES NOTHING.** The case a
    // table keyed on the index alone cannot see: the index is the live buffer's,
    // the generation is the one it had before, and the live occupant must
    // survive — with its `destroy()` never called, because a destroyed buffer
    // that something still holds a handle to is worse than a leaked one.
    const { replayer } = await readyWithDevice();
    const reissued = handle(
      deviceLocalBuffer.buffer.index,
      deviceLocalBuffer.buffer.generation + 1
    );
    replayer.replay(frameOf({ ...deviceLocalBuffer, buffer: reissued }, 27n));
    const live = replayer.buffers.get(reissued);
    let thrown = null;
    try {
      // The stale handle: the same index at the generation the slot no longer
      // holds.
      replayer.replay(
        frameOf({ ...destroyBuffer, buffer: deviceLocalBuffer.buffer }, 28n)
      );
    } catch (error) {
      thrown = error;
    }
    check(
      thrown === null &&
        live !== undefined &&
        live.destroys === 0 &&
        replayer.buffers.get(reissued) === live &&
        replayer.buffers.size === 1,
      `a destroy naming a stale generation is a no-op and leaves the live buffer alone (${String(thrown)}, ${live?.destroys} destroys, ${replayer.buffers.size} held)`
    );
  }
  {
    // The same claim for a surface, because the two share one table type and the
    // migration is what this is guarding: the surface pair behaved this way by
    // accident before — an index was never reissued — and has to behave this way
    // on purpose now.
    const canvas = stubCanvas('reissued');
    const replayer = new Replayer({
      gpu: stubGpu(async () => null),
      canvases: new Map([[createSurface.canvasId, canvas]]),
    });
    const reissued = handle(
      createSurface.surface.index,
      createSurface.surface.generation + 1
    );
    replayer.replay(frameOf({ ...createSurface, surface: reissued }, 29n));
    replayer.replay(
      frameOf({ ...destroySurface, surface: createSurface.surface }, 30n)
    );
    check(
      replayer.surfaces.get(reissued) === canvas.context &&
        replayer.surfaces.size === 1,
      `a DestroySurface naming a stale generation leaves the live surface alone (${replayer.surfaces.size} held)`
    );
  }
  {
    // **Two kinds, one set of handle bits, through the commands themselves.**
    // The buffer takes the surface's own handle, and neither table may see the
    // other — the opcode is the only thing that says which table an id indexes.
    const canvas = stubCanvas('shared-bits');
    const { replayer } = await readyWithDevice();
    replayer.replay(frameOf(deviceLocalBuffer, 31n));
    // A canvas the surface command can resolve, on the replayer that already
    // has a device: the registry is fixed at construction, so this drives the
    // surface against its own replayer and compares the tables' keys instead.
    const surfaced = new Replayer({
      gpu: stubGpu(async () => null),
      canvases: new Map([[createSurface.canvasId, canvas]]),
    });
    surfaced.replay(
      frameOf({ ...createSurface, surface: deviceLocalBuffer.buffer }, 32n)
    );
    check(
      replayer.buffers.get(deviceLocalBuffer.buffer) !== undefined &&
        replayer.surfaces.size === 0 &&
        surfaced.surfaces.get(deviceLocalBuffer.buffer) === canvas.context &&
        surfaced.buffers.size === 0,
      `a buffer handle indexes the buffer table and nothing else (${replayer.surfaces.size} surfaces beside the buffer, ${surfaced.buffers.size} buffers beside the surface)`
    );
  }

  // ---- where a buffer that cannot be created goes -------------------------
  //
  // There is no reply for `create_buffer` — identity is positional — so a
  // failure has one place to go: the queue `Device::take_error` drains, which
  // `crcbl_hal` documents as existing for WebGPU and which
  // `crcbl::engine`'s `GpuContext::acquire` reads every frame.
  // Every way of failing is driven here, because an error that goes nowhere is
  // the same bug as a dropped reply one seam over.
  {
    // **A usage flag WebGPU has no bit for.** `DEVICE_ADDRESS` requires
    // `Features::BUFFER_DEVICE_ADDRESS`, which this backend can never report —
    // WebGPU has no raw GPU pointers — so the creation is refused rather than
    // granted without it. Dropping the bit would hand back a buffer whose
    // address cannot be taken and move the failure to whatever dereferences it.
    const { replayer, device } = await readyWithDevice();
    replayer.replay(
      frameOf(
        { ...deviceLocalBuffer, usage: ['STORAGE', 'DEVICE_ADDRESS'] },
        33n
      )
    );
    const reason = replayer.takeError();
    check(
      device.created.length === 0 &&
        replayer.buffers.size === 0 &&
        String(reason).includes('DEVICE_ADDRESS'),
      `a usage flag with no GPUBufferUsage bit is refused and named (${device.created.length} created, ${JSON.stringify(reason)})`
    );
    check(
      replayer.takeError() === null,
      'and the queue is empty once that error has been taken'
    );
  }
  {
    // **A size no `GPUSize64` carries exactly.** The wire's size is a `u64` and
    // WebGPU's is a JavaScript number, so the fixture's `u64::MAX` would be
    // passed on rounded — a buffer of a size nobody asked for, created
    // successfully. This is the fixture's third descriptor replayed exactly as
    // it was written.
    const { replayer, device } = await readyWithDevice();
    replayer.replay(frameOf(hostReadbackBuffer, 34n));
    const reason = replayer.takeError();
    check(
      device.created.length === 0 &&
        replayer.buffers.size === 0 &&
        String(reason).includes(String(hostReadbackBuffer.size)),
      `a size past 2^53 is refused with the number written out (${device.created.length} created, ${JSON.stringify(reason)})`
    );
  }
  {
    // **A buffer command before any device opened.** `create_buffer` is a device
    // method, so this is an ordering bug on the far side, and recording it is
    // what makes it visible at the command that was too early rather than at
    // whatever draws with the handle later.
    const replayer = new Replayer({ gpu: stubGpu(async () => null) });
    replayer.replay(frameOf(deviceLocalBuffer, 35n));
    const reason = replayer.takeError();
    check(
      replayer.buffers.size === 0 &&
        String(reason).includes('before any device opened'),
      `a CreateBuffer with no device is refused and says so (${JSON.stringify(reason)})`
    );
  }
  {
    // **A `createBuffer` that throws.** Most WebGPU failures do not — they
    // arrive on the device's error channel, which is the check below — but an
    // allocation failure may, and a throw out of `replay` would abandon every
    // command after it in the frame.
    const device = stubDevice([], {
      refuseBuffers: new Error('out of memory'),
    });
    const { replayer } = await readyWithDevice({ device });
    let thrown = null;
    try {
      replayer.replay(frameOf(deviceLocalBuffer, 36n));
    } catch (error) {
      thrown = error;
    }
    const reason = replayer.takeError();
    check(
      thrown === null &&
        replayer.buffers.size === 0 &&
        String(reason).includes('out of memory'),
      `a createBuffer that throws is recorded rather than thrown on (${String(thrown)}, ${JSON.stringify(reason)})`
    );
  }
  {
    // **What the browser says after the fact.** An invalid usage combination or
    // a size over `maxBufferSize` is not raised in the call at all: WebGPU hands
    // back a `GPUBuffer` and reports the reason on the device. A replayer that
    // never listened would see nothing but success.
    const { replayer, device } = await readyWithDevice();
    replayer.replay(frameOf(deviceLocalBuffer, 37n));
    device.report('Buffer usage (MAP_READ|STORAGE) is invalid');
    const reason = replayer.takeError();
    check(
      String(reason).includes('MAP_READ|STORAGE'),
      `an uncapturederror on the device reaches the take_error queue (${JSON.stringify(reason)})`
    );
    check(
      replayer.takeError() === null,
      'and each error is reported once, which is what take_error promises'
    );
  }

  // ---- and the ones a scope catches, which reach the same log ------------
  //
  // THE PATH THAT WOULD FAIL SILENTLY. `Replayer#replay` opens an error scope
  // per filter around every flush that carries commands, and a scope is
  // **exclusive**: what it captures never reaches the `uncapturederror`
  // listener the arm above drives. So these are not decoration on top of that
  // arm — they are the arm that catches the regression it cannot. Cut the feed
  // from `popErrorScope` into the error queue and the device stops reporting
  // anything a command caused, while every check above still passes, because
  // every one of them reports with no flush open.
  {
    const device = stubDevice([], {
      reportOnBuffers: {
        message: 'Buffer usage (MAP_READ|STORAGE) is invalid',
      },
    });
    const { replayer } = await readyWithDevice({ device });
    replayer.replay(frameOf(deviceLocalBuffer, 37n));
    check(
      replayer.pendingErrors === 0,
      `the scope holds it until the pop, so the call itself queues nothing (${replayer.pendingErrors})`
    );
    await settle();
    const reason = replayer.takeError();
    check(
      String(reason).includes('MAP_READ|STORAGE') &&
        String(reason).includes('during command 37'),
      `an error the flush's scope caught reaches the queue naming that command (${JSON.stringify(reason)})`
    );
    check(
      replayer.takeError() === null,
      'once, rather than once per scope the flush pushed'
    );
    check(
      device.scopes.length === 0,
      `and the flush left nothing on the device's scope stack (${device.scopes.length})`
    );
  }
  {
    // **AND NOT ONLY VALIDATION.** A device out of room reports a
    // `GPUOutOfMemoryError`, which no `'validation'` scope catches — it would
    // propagate past one and land on the listener, unattributed, with every
    // check above still green. The flush pushes a scope per filter precisely so
    // that this one is attributed too, and this is the arm that fails if a
    // filter is dropped from that list.
    const device = stubDevice([], {
      reportOnBuffers: {
        message: 'Not enough memory left to allocate 4 GiB',
        type: 'out-of-memory',
      },
    });
    const { replayer } = await readyWithDevice({ device });
    replayer.replay(frameOf(deviceLocalBuffer, 50n));
    await settle();
    const reason = replayer.takeError();
    check(
      String(reason).includes('Not enough memory left') &&
        String(reason).includes('during command 50'),
      `an out-of-memory error is attributed too, not only a validation one (${JSON.stringify(reason)})`
    );
  }
  {
    // **A RANGE IS WHAT PER-FLUSH BUYS, AND THE RANGE IS THE WHOLE FLUSH.**
    // The stream's design left the granularity open;
    // `web/tools/error-scope-bench.mjs` measured it and per-flush is what was
    // built, so what a browser's own refusal can say is "one of these commands",
    // not "this one". A flush of two names both.
    const device = stubDevice([], {
      reportOnBuffers: { message: 'Buffer size 0 is invalid' },
    });
    const { replayer } = await readyWithDevice({ device });
    replayer.replay({
      baseSequence: 60n,
      commands: [deviceLocalBuffer, hostUploadBuffer],
    });
    await settle();
    const reason = replayer.takeError();
    check(
      String(reason).includes('during commands 60–61'),
      `a flush of two names the range it covered (${JSON.stringify(reason)})`
    );
    // ONE LINE FOR THE FLUSH, NOT ONE PER COMMAND THAT FAILED IN IT. Both
    // creates reported, and a scope answers with the *first* error it caught —
    // so what the range buys is a range, and what it costs is that a second
    // failure inside the same flush is not separately named. That is the trade
    // per-flush granularity is, spelled out.
    check(
      replayer.takeError() === null,
      'and the scope answered once for the whole flush, not once per command'
    );
  }
  {
    // **EVERY FILTER, WHICH IS WHAT KEEPS THE TWO MECHANISMS FROM BOTH MISSING.**
    // An error no pushed scope's filter matches propagates outward and reaches
    // `uncapturederror` — so a flush covering only `'validation'` would attribute
    // validation failures and leave out-of-memory ones to the listener. Covering
    // the specification's whole domain is what makes the flush's answer complete.
    const device = stubDevice();
    const { replayer } = await readyWithDevice({ device });
    check(
      device.pushed.length === 0,
      `the flushes that opened the device pushed no scope (${device.pushed.length})`
    );
    replayer.replay({ baseSequence: 80n, commands: [] });
    check(
      device.pushed.length === 0,
      'and a frame carrying no commands pushes none either — the pump finds one ' +
        'of those on almost every animation frame of every page'
    );
    replayer.replay(frameOf(deviceLocalBuffer, 81n));
    const pushed = [...device.pushed].sort();
    check(
      JSON.stringify(pushed) === JSON.stringify([...ERROR_FILTERS].sort()),
      `a flush that carries a command pushes a scope for every GPUErrorFilter (${pushed.join(', ')})`
    );
  }
  {
    // **A THROW MUST NOT LEAVE THE SCOPES PUSHED.** `replay` throws on an opcode
    // it cannot execute, and a flush that left three scopes behind would have
    // every later flush nest three more — an unbounded stack whose captures
    // nothing will ever pop, which is the device silently ceasing to report.
    const device = stubDevice();
    const { replayer } = await readyWithDevice({ device });
    let thrown = null;
    try {
      replayer.replay(frameOf({ name: 'NoSuchCommandExists' }, 90n));
    } catch (error) {
      thrown = error;
    }
    check(
      thrown instanceof ReplayError && device.scopes.length === 0,
      `a flush that throws still pops its scopes (${String(thrown)}, ${device.scopes.length} left)`
    );
  }
  {
    // **The queue is bounded, and says when it dropped something.**
    // `uncapturederror` can fire every frame for as long as a page is open, and
    // a reader can be slow or absent — this one takes nothing until the flood is
    // over. The first errors are kept, because what went wrong first caused the
    // rest; what must not happen is the rest disappearing silently.
    const { replayer, device } = await readyWithDevice();
    const over = 3;
    for (let i = 0; i < MAX_PENDING_ERRORS + over; i += 1) {
      device.report(`error ${i}`);
    }
    check(
      replayer.pendingErrors === MAX_PENDING_ERRORS,
      `the queue stops at ${MAX_PENDING_ERRORS} (${replayer.pendingErrors} held)`
    );
    const drained = [];
    for (
      let error = replayer.takeError();
      error !== null;
      error = replayer.takeError()
    ) {
      drained.push(error);
    }
    check(
      drained.length === MAX_PENDING_ERRORS + 1 &&
        // The oldest are the ones kept: what went wrong first caused the rest.
        drained[0].endsWith('error 0') &&
        drained[MAX_PENDING_ERRORS - 1].endsWith(
          `error ${MAX_PENDING_ERRORS - 1}`
        ) &&
        drained[MAX_PENDING_ERRORS].includes(String(over)),
      `and the last thing out of it names the ${over} it refused (${JSON.stringify(drained[drained.length - 1])})`
    );
    check(
      replayer.takeError() === null,
      'after which it is empty rather than repeating the summary'
    );
  }

  // ---- and how the queue reaches wasm: the TakeError command --------------
  //
  // THE CHECK THE STUB COULD NOT FAIL. Until `Device::take_error` was wired,
  // everything above proved only that this file's own queue held the message:
  // nothing carried it across, so a machine whose GPU refused work reached the
  // engine as a healthy device drawing nothing, for minutes, with nothing for
  // the user to report. What is asserted here is the crossing — that the text
  // the browser produced is the text in the reply buffer wasm decodes.
  {
    const { replayer, device } = await readyWithDevice();
    device.report('Buffer usage (MapRead|Storage) is invalid');
    device.report('vkAllocateMemory failed with VK_ERROR_OUT_OF_DEVICE_MEMORY');
    replayer.replay(frameOf({ name: 'TakeError' }, 40n));
    const answered = decodeOneReply(replayer.replies);
    checkEqual(
      answered,
      {
        tag: 'DeviceErrors',
        sequence: 40n,
        messages: [
          'the device reported Buffer usage (MapRead|Storage) is invalid',
          'the device reported vkAllocateMemory failed with ' +
            'VK_ERROR_OUT_OF_DEVICE_MEMORY',
        ],
      },
      'the errors the device reported cross to wasm, in the order they happened'
    );

    // ONE LOG, TWO READERS, AND NEITHER EATS THE OTHER'S. The browser parity
    // gate proves "zero device errors per scene" by draining `takeError()`; the
    // day wasm started draining the same queue, that check would have stopped
    // seeing anything and gone on passing. So the same two messages are still
    // here for this side.
    check(
      replayer.pendingErrors === 2 &&
        replayer.takeError() ===
          'the device reported Buffer usage (MapRead|Storage) is invalid' &&
        replayer.takeError() ===
          'the device reported vkAllocateMemory failed with ' +
            'VK_ERROR_OUT_OF_DEVICE_MEMORY' &&
        replayer.takeError() === null,
      'and the gate still sees every one of them on its own cursor'
    );

    // …and each reader is done once it has taken them: a second ask answers
    // with nothing rather than the same errors again.
    replayer.clear();
    replayer.replay(frameOf({ name: 'TakeError' }, 41n));
    checkEqual(
      decodeOneReply(replayer.replies),
      { tag: 'DeviceErrors', sequence: 41n, messages: [] },
      'a second ask is answered with an empty list rather than left unanswered'
    );
  }
  {
    // **A flood crosses whole, and what would not fit is still named.** The two
    // caps meet here: the log holds `MAX_PENDING_ERRORS` and one reply carries
    // `MAX_DEVICE_ERRORS`, which are the same number today — so a full log
    // crosses in a single ask and it is the *log's* cap that bites first, not
    // the reply's. What must not happen either way is a message disappearing
    // without a word: the ones refused for want of room come out as the
    // synthesised line, on this reader's cursor exactly as on the gate's.
    const over = 3;
    const { replayer, device } = await readyWithDevice();
    for (let i = 0; i < MAX_PENDING_ERRORS + over; i += 1) {
      device.report(`error ${i}`);
    }
    replayer.replay(frameOf({ name: 'TakeError' }, 42n));
    const first = decodeOneReply(replayer.replies);
    check(
      first?.messages?.length === MAX_DEVICE_ERRORS &&
        first.messages[0] === 'the device reported error 0' &&
        first.messages[MAX_DEVICE_ERRORS - 1] ===
          `the device reported error ${MAX_PENDING_ERRORS - 1}`,
      `the ask carries ${MAX_DEVICE_ERRORS} of them, oldest first (${first?.messages?.length})`
    );
    replayer.clear();
    replayer.replay(frameOf({ name: 'TakeError' }, 43n));
    const rest = decodeOneReply(replayer.replies);
    check(
      rest?.messages?.length === 1 &&
        rest.messages[0].includes(String(over)) &&
        rest.messages[0].includes('dropped'),
      `and the next ask names the ${over} there was no room for (${JSON.stringify(rest?.messages)})`
    );
  }

  // ---- a readback: the three answers a poll has ---------------------------
  //
  // THE CHECKS THAT WOULD HAVE CAUGHT THE HANG. Until `ReadbackFailed` existed, a
  // `mapAsync` that rejected left the request filed `'mapping'` and every poll
  // after it answered `Pending` — so `Device::poll_readback` told its caller
  // "ask again next frame" for the rest of the process, and the caller, which
  // has no deadline and no other channel, did. The reason reached `take_error`,
  // which tells the engine its device is unwell and tells the readback nothing.
  //
  // So what is asserted below is not that the new reply encodes: it is that one
  // ARRIVES, for every way a map can settle wrong, and that a poll after it
  // still says failed rather than dropping back into the loop.
  //
  // The fixture's poll and destroy name a readback of their own, so each is
  // re-aimed at the request the check actually made — a poll of somebody else's
  // handle is its own case, and it is the last one here.
  const readbackBuffer = {
    ...deviceLocalBuffer,
    memory: 'HostReadback',
    usage: ['TRANSFER_DST'],
  };
  /** The fixture's request, aimed at a buffer the check created. */
  const readbackOf = (buffer, size) => ({
    ...readbackImmediate,
    buffer,
    offset: 0n,
    size,
  });
  /** @param {{ index: number, generation: number }} readback */
  const pollFor = (readback) => ({ ...pollReadback, readback });
  const MAPPED = readbackImmediate.readback;
  {
    // The ordinary path first, so the failures below are a difference from
    // something that works rather than the only behaviour observed.
    const { replayer } = await readyWithDevice();
    replayer.replay(frameOf(readbackBuffer, 50n));
    const buffer = replayer.buffers.get(deviceLocalBuffer.buffer);
    replayer.replay(frameOf(readbackOf(deviceLocalBuffer.buffer, 16n), 51n));
    replayer.replay(frameOf(pollFor(MAPPED), 52n));
    checkEqual(
      decodeOneReply(replayer.replies),
      { tag: 'ReadbackPending', sequence: 52n, readback: MAPPED },
      'a poll before the map resolves answers Pending'
    );
    await settle();
    replayer.clear();
    replayer.replay(frameOf(pollFor(MAPPED), 53n));
    const answered = decodeOneReply(replayer.replies);
    check(
      answered?.tag === 'ReadbackReady' &&
        answered.data?.length === 16 &&
        answered.data[1] === 1,
      `and once it has, the mapped bytes cross (${shown(answered)}, ${answered?.data?.length} bytes)`
    );
    check(
      buffer?.maps.length === 1 &&
        buffer.maps[0].offset === 0 &&
        buffer.maps[0].size === 16,
      `the map asked for the range the request named (${JSON.stringify(buffer?.maps)})`
    );
    replayer.replay(frameOf({ ...destroyReadback, readback: MAPPED }, 54n));
    check(
      buffer?.unmaps === 1,
      `and the destroy unmaps it (${buffer?.unmaps})`
    );
  }
  {
    // **A `mapAsync` that rejects.** A buffer destroyed before the map
    // resolved, a range the browser will not map: WebGPU reports both by
    // rejecting the promise, so this one rejection stands for the set. What must
    // reach wasm is that the readback is over. (A device lost mid-map rejects
    // here too and is *not* filed here — it has a section of its own further
    // down, because it is one event for the whole replayer rather than this
    // request's own failure.)
    const { replayer } = await readyWithDevice();
    replayer.replay(frameOf(readbackBuffer, 55n));
    const buffer = replayer.buffers.get(deviceLocalBuffer.buffer);
    buffer.mapRejects = new Error('Device was lost');
    replayer.replay(frameOf(readbackOf(deviceLocalBuffer.buffer, 16n), 56n));
    await settle();
    replayer.clear();
    replayer.replay(frameOf(pollFor(MAPPED), 57n));
    const answered = decodeOneReply(replayer.replies);
    check(
      answered?.tag === 'ReadbackFailed' &&
        answered.sequence === 57n &&
        String(answered.reason).includes('Device was lost'),
      `a rejected map answers the poll with the failure and the browser's words (${shown(answered)})`
    );
    checkEqual(
      answered?.readback,
      MAPPED,
      'and names the readback it was about'
    );
    // **And it stays failed.** Answering `Pending` on the second poll would put
    // the caller straight back in the loop this reply exists to end.
    replayer.clear();
    replayer.replay(frameOf(pollFor(MAPPED), 58n));
    check(
      decodeOneReply(replayer.replies)?.tag === 'ReadbackFailed',
      'and a later poll says failed again rather than dropping back to Pending'
    );
    // The error queue still hears about it: the engine's health check and the
    // one caller waiting on these bytes are different readers asking different
    // questions, and the day this reply landed the queue must not have gone
    // quiet.
    check(
      String(replayer.takeError()).includes('Device was lost'),
      'and the device error queue still carries the reason too'
    );
  }
  {
    // **A `getMappedRange` that throws after the map resolved.** The buffer went
    // away between the two turns of the event loop, which is a different moment
    // from a rejected map and the same outcome for the request — so it must not
    // be the one path that leaves the entry `'mapping'`.
    const { replayer } = await readyWithDevice();
    replayer.replay(frameOf(readbackBuffer, 59n));
    const buffer = replayer.buffers.get(deviceLocalBuffer.buffer);
    buffer.rangeThrows = new Error('buffer is destroyed');
    replayer.replay(frameOf(readbackOf(deviceLocalBuffer.buffer, 16n), 60n));
    await settle();
    replayer.clear();
    replayer.replay(frameOf(pollFor(MAPPED), 61n));
    const answered = decodeOneReply(replayer.replies);
    check(
      answered?.tag === 'ReadbackFailed' &&
        String(answered.reason).includes('buffer is destroyed'),
      `a mapped range that throws is a failed readback, not a stuck one (${shown(answered)})`
    );
  }
  {
    // **A readback destroyed while its map is still out.** This is the ordinary
    // way for a caller to give one up: `crcbl-render`'s culling-statistics ring
    // polls a slot once, when the ring comes round to it, and releases it
    // whatever that poll answered — so on a frame heavy enough that the map has
    // not settled in a whole turn of the ring, the release lands on a request
    // still in flight. The release *is* an `unmap`, and `unmap` cancels a map in
    // flight by rejecting it with an `AbortError`, so it arrives at the same
    // `.catch` a device lost mid-map would.
    //
    // Filing it there is what the lantern demo hit: `readback … could not be
    // mapped: AbortError: … Buffer was unmapped before mapping was resolved` on
    // the device error queue, and any message `take_error` hands back is
    // something `Engine::acquire` stops the frame loop over. So an abandoned
    // readback took the demo down with it. What has to hold is that the buffer
    // is still released and that neither reader of the queue hears a word.
    const { replayer } = await readyWithDevice();
    replayer.replay(frameOf(readbackBuffer, 68n));
    const buffer = replayer.buffers.get(deviceLocalBuffer.buffer);
    buffer.mapDefers = true;
    replayer.replay(frameOf(readbackOf(deviceLocalBuffer.buffer, 16n), 69n));
    check(
      buffer?.maps.length === 1 && buffer.settleMap !== null,
      `the map is out and has not settled (${buffer?.maps.length} asked for)`
    );
    replayer.replay(frameOf({ ...destroyReadback, readback: MAPPED }, 70n));
    check(
      buffer?.unmaps === 1 && buffer.mapped === false,
      `the destroy still unmaps it, so no mapped buffer is left behind (${buffer?.unmaps} unmaps)`
    );
    await settle();
    replayer.clear();
    replayer.replay(frameOf({ name: 'TakeError' }, 71n));
    checkEqual(
      decodeOneReply(replayer.replies),
      { tag: 'DeviceErrors', sequence: 71n, messages: [] },
      'and the cancellation it caused reaches wasm as no error at all'
    );
    const gate = replayer.takeError();
    check(
      gate === null,
      `nor does it reach the gate's own cursor (${JSON.stringify(gate)})`
    );
  }
  {
    // **A map that resolved and a destroy in the same turn of the event loop.**
    // The promise has already settled, so this one does not land in the `.catch`
    // at all: the `.then` runs a microtask later, against a buffer the destroy
    // has since unmapped, and `getMappedRange` on one whose mapping is gone
    // throws — into that same `.catch`, one moment further on. The same
    // abandonment, and it has to be as quiet.
    const { replayer } = await readyWithDevice();
    replayer.replay(frameOf(readbackBuffer, 72n));
    const buffer = replayer.buffers.get(deviceLocalBuffer.buffer);
    buffer.mapDefers = true;
    replayer.replay(frameOf(readbackOf(deviceLocalBuffer.buffer, 16n), 73n));
    // Settled and destroyed without yielding in between, which is the whole of
    // this case: the replayer's `.then` has not had a turn yet.
    buffer.settleMap();
    replayer.replay(frameOf({ ...destroyReadback, readback: MAPPED }, 74n));
    await settle();
    replayer.clear();
    replayer.replay(frameOf({ name: 'TakeError' }, 75n));
    checkEqual(
      decodeOneReply(replayer.replies),
      { tag: 'DeviceErrors', sequence: 75n, messages: [] },
      'a map that resolved into a destroy is silent too, rather than a range that threw'
    );
  }
  {
    // **THE DEVICE DYING UNDER AN IN-FLIGHT READBACK.** An MX550 laptop
    // reported two messages on consecutive loads of the deployed demos —
    // `vkAllocateMemory failed with VK_ERROR_OUT_OF_DEVICE_MEMORY` while
    // creating a kilobyte-sized buffer on a GPU with 1.9 GB free, and
    // `mapAsync … [Device "lantern"] is lost` — and neither was about memory or
    // about mapping. They were one device dying, reported through whichever
    // call touched it next, because `GPUDevice.lost` was not watched at all.
    //
    // So what is asserted here is that the loss is what arrives: recorded once,
    // named with the browser's own reason and message, and answered identically
    // by everything that comes after it.
    const message = 'Device lost: the GPU process crashed';
    const lost = `the device was lost: unknown: ${message}`;
    const { replayer, device } = await readyWithDevice();
    replayer.replay(frameOf(readbackBuffer, 76n));
    const buffer = replayer.buffers.get(deviceLocalBuffer.buffer);
    buffer.mapDefers = true;
    replayer.replay(frameOf(readbackOf(deviceLocalBuffer.buffer, 16n), 77n));
    device.lose('unknown', message);
    await settle();
    checkEqual(
      replayer.lost,
      { reason: 'unknown', message, text: lost },
      'the loss is recorded with the reason and the message the browser gave'
    );
    // The rejection the loss causes, arriving after it — which is the order the
    // specification's "lose the device" gives, resolving `lost` before it
    // completes the steps waiting on the loss. The words are Chromium's.
    buffer.settleMap(
      new DOMException(
        "Failed to execute 'mapAsync' on 'GPUBuffer': [Device \"lantern\"] is lost.",
        'AbortError'
      )
    );
    await settle();
    replayer.clear();
    replayer.replay(frameOf(pollFor(MAPPED), 78n));
    const answered = decodeOneReply(replayer.replies);
    check(
      answered?.tag === 'ReadbackFailed' && answered.reason === lost,
      `a readback in flight when the device died fails with the loss, not the AbortError (${shown(answered)})`
    );
    replayer.clear();
    replayer.replay(frameOf({ name: 'TakeError' }, 79n));
    checkEqual(
      decodeOneReply(replayer.replies),
      { tag: 'DeviceErrors', sequence: 79n, messages: [lost] },
      'and the queue carries the loss once, rather than a map that could not be mapped'
    );
    // A command after the loss touches nothing: the device is a corpse, and
    // asking it for a buffer is how a page ends up reading an allocation
    // failure on a GPU with two spare gigabytes.
    replayer.clear();
    replayer.replay(frameOf(deviceLocalBuffer, 80n));
    check(
      device.created.length === 1,
      `a later create is not put to the dead device (${device.created.length} asked for)`
    );
    // …and the commands that owe a reply still answer, with the same sentence.
    // An unanswered sequence is registered on the far side for ever.
    replayer.clear();
    replayer.replay(frameOf(FROM_FIXTURE.surfaceCaps, 81n));
    const caps = decodeOneReply(replayer.replies);
    check(
      caps?.tag === 'SurfaceCapsFailed' &&
        caps.cause === 0x00 &&
        caps.reason === lost,
      `a capability query after the loss is refused with it (${shown(caps)})`
    );
    replayer.clear();
    replayer.replay(frameOf(FROM_FIXTURE.requestDevice, 82n));
    await settle();
    const reopened = decodeOneReply(replayer.replies);
    check(
      reopened?.tag === 'DeviceFailed' && reopened.reason === lost,
      `and so is a second device request (${shown(reopened)})`
    );
  }
  {
    // **A DEVICE DESTROYED ON PURPOSE IS NOT A FAILURE.** `GPUDeviceLostReason`
    // is exactly `'unknown'` and `'destroyed'`, and only `GPUDevice.destroy()`
    // produces the second — so a `'destroyed'` loss is somebody tearing down,
    // which on this page is `demo.js`'s `pagehide`. Reporting it would put an
    // error on the queue `Engine::acquire` stops the frame loop over, on every
    // ordinary page close.
    //
    // It is still terminal: a destroyed device serves no readback either.
    const message = 'Device was destroyed.';
    const lost = `the device was lost: destroyed: ${message}`;
    const { replayer, device } = await readyWithDevice();
    replayer.replay(frameOf(readbackBuffer, 83n));
    const buffer = replayer.buffers.get(deviceLocalBuffer.buffer);
    buffer.mapDefers = true;
    replayer.replay(frameOf(readbackOf(deviceLocalBuffer.buffer, 16n), 84n));
    device.lose('destroyed', message);
    await settle();
    checkEqual(
      replayer.lost,
      { reason: 'destroyed', message, text: lost },
      'a deliberate destroy is recorded like any other loss'
    );
    replayer.clear();
    replayer.replay(frameOf({ name: 'TakeError' }, 85n));
    checkEqual(
      decodeOneReply(replayer.replies),
      { tag: 'DeviceErrors', sequence: 85n, messages: [] },
      'and reaches wasm as no error at all'
    );
    const gate = replayer.takeError();
    check(
      gate === null,
      `nor does it reach the gate's own cursor (${JSON.stringify(gate)})`
    );
    replayer.clear();
    replayer.replay(frameOf(pollFor(MAPPED), 86n));
    const answered = decodeOneReply(replayer.replies);
    check(
      answered?.tag === 'ReadbackFailed' && answered.reason === lost,
      `and the readback it was holding is still settled rather than left polling (${shown(answered)})`
    );
  }
  {
    // **A REJECTION AND THE LOSS IN ONE TURN OF THE EVENT LOOP**, rejected
    // first. The map is settled and only then is the device lost, with nothing
    // awaited in between, because a browser losing a device does both inside
    // one turn and the replayer must not depend on which it did first. The
    // words are the ones Chromium was watched rejecting with when a
    // `GPUDevice.destroy()` landed on an outstanding map: it cancels through
    // the *buffer* rather than through the loss, so the rejection says nothing
    // about a device at all.
    const message = 'Device was destroyed.';
    const lost = `the device was lost: unknown: ${message}`;
    const { replayer, device } = await readyWithDevice();
    replayer.replay(frameOf(readbackBuffer, 87n));
    const buffer = replayer.buffers.get(deviceLocalBuffer.buffer);
    buffer.mapDefers = true;
    replayer.replay(frameOf(readbackOf(deviceLocalBuffer.buffer, 16n), 88n));
    buffer.settleMap(
      new DOMException(
        "Failed to execute 'mapAsync' on 'GPUBuffer': " +
          'Buffer was unmapped before mapping was resolved.',
        'AbortError'
      )
    );
    device.lose('unknown', message);
    await settle();
    replayer.clear();
    replayer.replay(frameOf(pollFor(MAPPED), 89n));
    const answered = decodeOneReply(replayer.replies);
    check(
      answered?.tag === 'ReadbackFailed' && answered.reason === lost,
      `a map rejected in the same turn as the loss is answered with the loss (${shown(answered)})`
    );
    replayer.clear();
    replayer.replay(frameOf({ name: 'TakeError' }, 90n));
    checkEqual(
      decodeOneReply(replayer.replies),
      { tag: 'DeviceErrors', sequence: 90n, messages: [lost] },
      'and the queue carries the loss alone, not the unmap it looked like'
    );
  }
  {
    // **The three requests this replayer refuses before the browser is asked.**
    // Each used to record an error and file nothing, so the poll that followed
    // found no entry and answered `Pending` — the same dead end by another
    // route. Every one of them now settles the request it names.
    const refusals = [
      {
        what: 'a request before any device opened',
        readback: MAPPED,
        said: 'before any device opened',
        async build() {
          const replayer = new Replayer({ gpu: stubGpu(async () => null) });
          replayer.replay(
            frameOf(readbackOf(deviceLocalBuffer.buffer, 16n), 62n)
          );
          return replayer;
        },
      },
      {
        what: "a request naming an 'after' semaphore",
        readback: readbackAfterSemaphore.readback,
        said: "'after' semaphore",
        async build() {
          const { replayer } = await readyWithDevice();
          replayer.replay(frameOf(readbackBuffer, 63n));
          replayer.replay(frameOf(readbackAfterSemaphore, 64n));
          return replayer;
        },
      },
      {
        what: 'a request reading a buffer nothing created',
        readback: MAPPED,
        said: 'no live buffer under',
        async build() {
          const { replayer } = await readyWithDevice();
          replayer.replay(frameOf(readbackOf(handle(200, 1), 16n), 65n));
          return replayer;
        },
      },
    ];
    for (const { what, readback, said, build } of refusals) {
      const replayer = await build();
      replayer.clear();
      replayer.replay(frameOf(pollFor(readback), 66n));
      const answered = decodeOneReply(replayer.replies);
      check(
        answered?.tag === 'ReadbackFailed' &&
          String(answered.reason).includes(said),
        `${what} answers its poll with the refusal (${shown(answered)})`
      );
    }
  }
  {
    // **A poll of a handle nothing was requested under.** It cannot become
    // ready — there is nothing to become ready — so `Pending` is an instruction
    // to wait for something that does not exist. The sequence is registered on
    // the far side either way and must be answered, which is why this is a
    // failure rather than silence. The fixture's own poll names exactly such a
    // handle, so it is replayed here unchanged.
    const { replayer } = await readyWithDevice();
    replayer.replay(frameOf(pollReadback, 67n));
    const answered = decodeOneReply(replayer.replies);
    check(
      answered?.tag === 'ReadbackFailed' &&
        String(answered.reason).includes('no in-flight readback under'),
      `a poll of an unknown readback is answered, and answered as failed (${shown(answered)})`
    );
  }

  // ---- the BufferUsage → GPUBufferUsage mapping, flag by flag -------------
  //
  // Spelled out here rather than compared against the table it is testing, for
  // the reason the feature mapping below is: a check that imported the mapping
  // would agree with whatever it says. Each flag on its own, so one wired to the
  // wrong bit names itself instead of hiding inside a union.
  {
    for (const [name, bit, webgpu] of [
      ['TRANSFER_SRC', GPU_BUFFER_USAGE.COPY_SRC, 'COPY_SRC'],
      ['TRANSFER_DST', GPU_BUFFER_USAGE.COPY_DST, 'COPY_DST'],
      ['UNIFORM', GPU_BUFFER_USAGE.UNIFORM, 'UNIFORM'],
      ['STORAGE', GPU_BUFFER_USAGE.STORAGE, 'STORAGE'],
      ['INDEX', GPU_BUFFER_USAGE.INDEX, 'INDEX'],
      ['INDIRECT', GPU_BUFFER_USAGE.INDIRECT, 'INDIRECT'],
      ['QUERY_RESOLVE', GPU_BUFFER_USAGE.QUERY_RESOLVE, 'QUERY_RESOLVE'],
    ]) {
      checkEqual(
        webgpuBufferUsageFor([name], 'DeviceLocal'),
        { bits: bit, unsatisfiable: [] },
        `BufferUsage::${name} maps to GPUBufferUsage.${webgpu} and to nothing else`
      );
    }
    // The one flag with nothing behind it. Named rather than dropped, and the
    // bits that *did* map are still reported — the caller refuses the whole
    // creation, so what matters is that the refusal can say which flag did it.
    checkEqual(
      webgpuBufferUsageFor(['STORAGE', 'DEVICE_ADDRESS'], 'DeviceLocal'),
      {
        bits: GPU_BUFFER_USAGE.STORAGE,
        unsatisfiable: ['BufferUsage::DEVICE_ADDRESS'],
      },
      'BufferUsage::DEVICE_ADDRESS has no GPUBufferUsage bit and comes back unsatisfiable'
    );
    for (const [memory, bits, why] of [
      [
        'DeviceLocal',
        0,
        'nothing, which is what lets the buffer be device-local',
      ],
      [
        'HostUpload',
        GPU_BUFFER_USAGE.COPY_DST,
        'COPY_DST, for queue.writeBuffer',
      ],
      ['HostReadback', GPU_BUFFER_USAGE.MAP_READ, 'MAP_READ, for mapAsync'],
    ]) {
      checkEqual(
        webgpuBufferUsageFor([], memory),
        { bits, unsatisfiable: [] },
        `MemoryLocation::${memory} adds ${why}`
      );
    }
    // A location this file does not know is a decoder that grew a variant, and
    // it must not be quietly treated as device-local — that would place memory
    // the seam placed deliberately somewhere else.
    checkEqual(
      webgpuBufferUsageFor([], 'HostSomethingElse'),
      { bits: 0, unsatisfiable: ['MemoryLocation::HostSomethingElse'] },
      'a memory location with no row is refused rather than read as DeviceLocal'
    );
  }
}
