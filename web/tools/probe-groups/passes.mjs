// Groups S, T, U, AG: clear readback, triangle draw, compute dispatch, and indirect compute.

/**
 * @param {object} ctx Shared driver helpers from `probe-groups.mjs`.
 */
export async function runPasses(ctx) {
  const { page, evaluate, until, check, group, TIMEOUT_MS } = ctx;

  // **THE DECISIVE GATE OF THE WHOLE TRACK, AND THE FIRST THAT READS PIXELS.**
  // Everything before this builds objects — a buffer, a texture, a pipeline — and
  // proves the browser accepted the descriptor this seam encoded. None of them
  // proves the backend puts the *right pixels* in memory, because none of them
  // renders and reads back. This does: wasm records a clear of a 64×64 texture to
  // a colour exact in 8 bits, a copy of it into a host-readable buffer, a submit
  // and a readback request; the page's own loop replays it; the browser's
  // `mapAsync` resolves a few frames later; and the bytes that come back on the
  // reply channel are asserted to be that colour, every pixel.
  //
  // `gpu-replay.mjs` cannot reach here: its stub buffer hands back whatever bytes
  // it likes, so a readback against it proves the bookkeeping and nothing about
  // the pixels. Only a real device clears a real texture, and only a real
  // `copyTextureToBuffer` and `mapAsync` carry the result back — which is why
  // this check is the one that a stub silently substituted for the backend fails.
  group('S — cleared pixels are read back from memory as the clear colour');

  const PROBE_READBACK_PIXELS = 64 * 64;
  const PROBE_READBACK_CLEAR_BYTES = [64, 128, 191, 255];

  const readbackStart = await evaluate(
    page,
    `(async () => {
     const { startReadbackProbe } = await import('/engine/gpu-probe.js');
     const { exports, gpu } = globalThis.crcbl;
     const before = gpu.stats();
     return {
       started: startReadbackProbe({ exports }),
       replayed: before.replayed,
     };
   })()`
  );
  // Poll across frames the way group G/H wait for the device: the page's rAF loop
  // replays the poll and delivers its reply between these evaluations, and each
  // evaluation drains what has arrived, then queues another poll while the map is
  // still resolving. `readReadbackProbe` drains first, so a reply delivered since
  // the last frame is absorbed before another poll is queued — and a second poll
  // is never queued while one is unanswered, which `poll_readback` enforces.
  const readback = readbackStart?.started
    ? await until(async () =>
        evaluate(
          page,
          `(async () => {
           const { readReadbackProbe, pollReadbackProbe, READBACK } =
             await import('/engine/gpu-probe.js');
           const { exports, gpu } = globalThis.crcbl;
           const r = readReadbackProbe({ exports, memory: exports.memory });
           if (r.state === READBACK.FAILED || r.state === READBACK.UNDECODABLE) {
             const error = gpu.replayer.takeError();
             return { done: true, state: r.name, error: r.reason || error };
           }
           if (r.state !== READBACK.READY) {
             // Not yet — queue another poll for the loop to replay, and wait.
             pollReadbackProbe({ exports });
             return null;
           }
           // Ready: check every pixel here rather than shipping 16384 numbers
           // out over the protocol. \`want\` is the clear colour in 8-bit-exact
           // channels — 0.25/0.5/0.75/1.0 → 64/128/191/255.
           const want = ${JSON.stringify(PROBE_READBACK_CLEAR_BYTES)};
           let allMatch = r.bytes.length === ${PROBE_READBACK_PIXELS} * 4;
           let firstWrong = -1;
           for (let i = 0; i < r.bytes.length && allMatch; i += 1) {
             if (r.bytes[i] !== want[i % 4]) {
               allMatch = false;
               firstWrong = i;
             }
           }
           return {
             done: true,
             state: r.name,
             len: r.bytes.length,
             allMatch,
             firstWrong,
             // The first two texels, for a failure message a human can read.
             sample: [...r.bytes.slice(0, 8)],
             error: gpu.replayer.takeError(),
           };
         })()`
        )
      )
    : null;
  check(
    'S',
    'wasm encoded the readback setup frame — clear, copy, submit, request',
    readbackStart?.started === true,
    readbackStart?.started
      ? 'the clear-and-read frame is on the stream'
      : 'wasm would not encode it — no device has opened, or another channel is installed'
  );
  check(
    'S',
    'the cleared pixels came back from memory as the clear colour, every one',
    readback?.done === true &&
      readback.allMatch === true &&
      readback.len === PROBE_READBACK_PIXELS * 4,
    readback?.done !== true
      ? `no readback in ${TIMEOUT_MS} ms — the map never resolved or the reply never reached wasm`
      : readback.allMatch
        ? `${readback.len} bytes, every texel [${PROBE_READBACK_CLEAR_BYTES.join(', ')}]`
        : `state ${readback.state}, ${readback.len ?? 0} bytes, ` +
          `first wrong at byte ${readback.firstWrong} (sample ${JSON.stringify(readback.sample)} ` +
          `against [${PROBE_READBACK_CLEAR_BYTES.join(', ')}])` +
          `${readback.error ? ` — ${readback.error}` : ''}`
  );

  // **THE DRAW GATE, AND THE FIRST THAT PROVES A DRAW.** Group S proves a clear
  // reaches host memory. This proves a `setPipeline` + `draw` *overwrites* that
  // clear: wasm records a colour-only pipeline, a pass that clears the 64×64
  // texture to the blue clear and then binds the pipeline and draws a fullscreen
  // triangle whose fragment shader writes constant red, a copy into a host
  // buffer, a submit and a readback; the page loop replays it; and the bytes
  // that come back are asserted to be the red draw colour, every pixel — not the
  // blue clear underneath. A stub that skips the draw leaves blue and fails here;
  // only a real draw leaves red. `gpu-replay.mjs` cannot reach this for group S's
  // reason: only a real device rasterises a triangle into a real texture.
  group('T — a drawn triangle is read back as the draw colour, not the clear');

  const PROBE_DRAW_PIXELS = 64 * 64;
  const PROBE_DRAW_COLOR_BYTES = [255, 0, 0, 255];
  const PROBE_DRAW_CLEAR_BYTES = [64, 128, 191, 255];

  const drawStart = await evaluate(
    page,
    `(async () => {
     const { startDrawProbe } = await import('/engine/gpu-probe.js');
     const { exports } = globalThis.crcbl;
     return { started: startDrawProbe({ exports }) };
   })()`
  );
  // Poll across frames exactly as group S does: the page's rAF loop replays the
  // poll and delivers its reply between these evaluations, and each evaluation
  // drains what has arrived, then queues another poll while the map is still
  // resolving. `readDrawProbe` drains first, so a reply delivered since the last
  // frame is absorbed before another poll is queued.
  const draw = drawStart?.started
    ? await until(async () =>
        evaluate(
          page,
          `(async () => {
           const { readDrawProbe, pollDrawProbe, DRAW } =
             await import('/engine/gpu-probe.js');
           const { exports, gpu } = globalThis.crcbl;
           const r = readDrawProbe({ exports, memory: exports.memory });
           if (r.state === DRAW.FAILED || r.state === DRAW.UNDECODABLE) {
             const error = gpu.replayer.takeError();
             return { done: true, state: r.name, error: r.reason || error };
           }
           if (r.state !== DRAW.READY) {
             // Not yet — queue another poll for the loop to replay, and wait.
             pollDrawProbe({ exports });
             return null;
           }
           // Ready: check every pixel here rather than shipping 16384 numbers
           // out. \`want\` is the fragment's constant red; the clear beneath it
           // was blue, so a texel still blue is a draw that did not happen.
           const want = ${JSON.stringify(PROBE_DRAW_COLOR_BYTES)};
           let allMatch = r.bytes.length === ${PROBE_DRAW_PIXELS} * 4;
           let firstWrong = -1;
           for (let i = 0; i < r.bytes.length && allMatch; i += 1) {
             if (r.bytes[i] !== want[i % 4]) {
               allMatch = false;
               firstWrong = i;
             }
           }
           return {
             done: true,
             state: r.name,
             len: r.bytes.length,
             allMatch,
             firstWrong,
             // The first two texels, for a failure message a human can read.
             sample: [...r.bytes.slice(0, 8)],
             error: gpu.replayer.takeError(),
           };
         })()`
        )
      )
    : null;
  check(
    'T',
    'wasm encoded the draw setup frame — pipeline, clear, bind, draw, copy, request',
    drawStart?.started === true,
    drawStart?.started
      ? 'the draw-and-read frame is on the stream'
      : 'wasm would not encode it — no device has opened, or another channel is installed'
  );
  check(
    'T',
    'the drawn pixels came back as the draw colour, not the clear, every one',
    draw?.done === true &&
      draw.allMatch === true &&
      draw.len === PROBE_DRAW_PIXELS * 4,
    draw?.done !== true
      ? `no draw readback in ${TIMEOUT_MS} ms — the map never resolved or the reply never reached wasm`
      : draw.allMatch
        ? `${draw.len} bytes, every texel [${PROBE_DRAW_COLOR_BYTES.join(', ')}] (red), not the clear [${PROBE_DRAW_CLEAR_BYTES.join(', ')}] (blue)`
        : `state ${draw.state}, ${draw.len ?? 0} bytes, ` +
          `first wrong at byte ${draw.firstWrong} (sample ${JSON.stringify(draw.sample)} ` +
          `against [${PROBE_DRAW_COLOR_BYTES.join(', ')}]; the clear was [${PROBE_DRAW_CLEAR_BYTES.join(', ')}])` +
          `${draw.error ? ` — ${draw.error}` : ''}`
  );

  // **THE DISPATCH GATE, AND THE FIRST THAT PROVES A COMPUTE SHADER RAN.** Group T
  // proves a draw overwrites a clear. This proves a `dispatchWorkgroups` writes a
  // storage buffer: wasm records a compute pipeline whose shader sets every slot
  // of a 64-`u32` storage buffer to 0xDEADBEEF, a pass that binds and dispatches
  // it, a buffer→buffer copy into a host buffer, a submit and a readback; the
  // page loop replays it; and the 256 bytes that come back are asserted to be
  // 0xDEADBEEF in every 4-byte little-endian word. A fresh WebGPU buffer is
  // zero-initialised, so a stub that skips the dispatch reads back all zeros —
  // only a dispatch that actually ran writes the pattern. `gpu-replay.mjs` cannot
  // reach this: only a real device runs a compute shader into a real buffer.
  group('U — a compute shader’s storage-buffer writes are read back');

  const PROBE_DISPATCH_WORDS = 64;
  // 0xDEADBEEF as the little-endian bytes a `u32` holds it as.
  const PROBE_DISPATCH_PATTERN_BYTES = [0xef, 0xbe, 0xad, 0xde];

  const computeStart = await evaluate(
    page,
    `(async () => {
     const { startDispatchProbe } = await import('/engine/gpu-probe.js');
     const { exports } = globalThis.crcbl;
     return { started: startDispatchProbe({ exports }) };
   })()`
  );
  // Poll across frames exactly as group T does: the page's rAF loop replays the
  // poll and delivers its reply between these evaluations, and each evaluation
  // drains what has arrived, then queues another poll while the map is still
  // resolving. `readDispatchProbe` drains first, so a reply delivered since the
  // last frame is absorbed before another poll is queued.
  const compute = computeStart?.started
    ? await until(async () =>
        evaluate(
          page,
          `(async () => {
           const { readDispatchProbe, pollDispatchProbe, DISPATCH } =
             await import('/engine/gpu-probe.js');
           const { exports, gpu } = globalThis.crcbl;
           const r = readDispatchProbe({ exports, memory: exports.memory });
           if (r.state === DISPATCH.FAILED || r.state === DISPATCH.UNDECODABLE) {
             const error = gpu.replayer.takeError();
             return { done: true, state: r.name, error: r.reason || error };
           }
           if (r.state !== DISPATCH.READY) {
             // Not yet — queue another poll for the loop to replay, and wait.
             pollDispatchProbe({ exports });
             return null;
           }
           // Ready: check every word here rather than shipping 64 numbers out.
           // \`want\` is 0xDEADBEEF little-endian; a buffer left at zero is a
           // dispatch that did not happen.
           const want = ${JSON.stringify(PROBE_DISPATCH_PATTERN_BYTES)};
           let allMatch = r.bytes.length === ${PROBE_DISPATCH_WORDS} * 4;
           let firstWrong = -1;
           for (let i = 0; i < r.bytes.length && allMatch; i += 1) {
             if (r.bytes[i] !== want[i % 4]) {
               allMatch = false;
               firstWrong = i;
             }
           }
           return {
             done: true,
             state: r.name,
             len: r.bytes.length,
             allMatch,
             firstWrong,
             // The first two words, for a failure message a human can read.
             sample: [...r.bytes.slice(0, 8)],
             error: gpu.replayer.takeError(),
           };
         })()`
        )
      )
    : null;
  check(
    'U',
    'wasm encoded the dispatch setup frame — pipeline, pass, bind, dispatch, copy, request',
    computeStart?.started === true,
    computeStart?.started
      ? 'the dispatch-and-read frame is on the stream'
      : 'wasm would not encode it — no device has opened, or another channel is installed'
  );
  check(
    'U',
    'the dispatched storage buffer came back as 0xDEADBEEF, every word',
    compute?.done === true &&
      compute.allMatch === true &&
      compute.len === PROBE_DISPATCH_WORDS * 4,
    compute?.done !== true
      ? `no dispatch readback in ${TIMEOUT_MS} ms — the map never resolved or the reply never reached wasm`
      : compute.allMatch
        ? `${compute.len} bytes, every word 0xDEADBEEF [${PROBE_DISPATCH_PATTERN_BYTES.join(', ')}], not the zero-init a stub reads back`
        : `state ${compute.state}, ${compute.len ?? 0} bytes, ` +
          `first wrong at byte ${compute.firstWrong} (sample ${JSON.stringify(compute.sample)} ` +
          `against [${PROBE_DISPATCH_PATTERN_BYTES.join(', ')}])` +
          `${compute.error ? ` — ${compute.error}` : ''}`
  );

  // **THE INDIRECT-DISPATCH GATE, AND THE ONLY THING ANYWHERE THAT RUNS
  // `dispatchWorkgroupsIndirect` IN A BROWSER.** Group U proves a dispatch ran;
  // this proves a dispatch ran *with the workgroup counts a buffer named*. wasm
  // records the same compute frame with three differences: an args buffer filled
  // by `queue.writeBuffer`, a `dispatchWorkgroupsIndirect` reading it at a
  // non-zero offset, and a shader that tallies which workgroup indices ran
  // instead of writing one flat pattern. One invocation per workgroup, so the
  // tally IS the workgroup grid: the first slot counts every workgroup, and one
  // tally region per axis after it holds a mark at index `i` if a workgroup with
  // that index on that axis ran.
  //
  // WHY A WRONG COUNT FAILS RATHER THAN GOING UNNOTICED. The counts are not all
  // ones and no two are equal, and the bytes at the START of the args buffer are
  // a `1, 1, 1` decoy — so a replayer that dropped the offset dispatches one
  // workgroup, successfully, and reads back a tally of one. The slots past each
  // axis's count are asserted still zero, so dispatching MORE than was asked for
  // fails too, and the counter is asserted against the product, so three right
  // maxima reached by a wrong grid fail as well. A frame where the dispatch
  // never happened reads back all zeros. `gpu-replay.mjs` cannot reach any of
  // this: only a real device runs a compute shader off a real buffer.
  group('AG — a compute dispatch reads its workgroup counts out of a buffer');

  // `crates/crcbl-webgpu/src/probe.rs`'s `PROBE_DISPATCH_INDIRECT_*`, spelled
  // out here rather than imported: this half is the independent statement of
  // what the bytes must be, and `js_mirror` holds the state codes.
  const PROBE_DISPATCH_INDIRECT_WORDS = 64;
  const PROBE_DISPATCH_INDIRECT_COUNTS = [5, 3, 2];
  const PROBE_DISPATCH_INDIRECT_AXIS_SLOTS = 16;
  // The counter, then the X, Y and Z tally regions.
  const PROBE_DISPATCH_INDIRECT_BASES = [1, 17, 33];
  const PROBE_DISPATCH_INDIRECT_MARK = 0xc0ffee;
  // Where the real counts sit in the args buffer, and where the decoy the
  // dispatch must NOT read sits.
  const PROBE_DISPATCH_INDIRECT_ARGS_OFFSET = 16;
  const PROBE_DISPATCH_INDIRECT_DECOY_OFFSET = 0;
  const PROBE_DISPATCH_INDIRECT_WORKGROUPS =
    PROBE_DISPATCH_INDIRECT_COUNTS.reduce((a, b) => a * b, 1);

  const dispatchIndirectStart = await evaluate(
    page,
    `(async () => {
     const { startDispatchIndirectProbe } = await import('/engine/gpu-probe.js');
     const { exports } = globalThis.crcbl;
     return { started: startDispatchIndirectProbe({ exports }) };
   })()`
  );
  // Poll across frames exactly as group U does: the page's rAF loop replays the
  // poll and delivers its reply between these evaluations, and each evaluation
  // drains what has arrived, then queues another poll while the map is still
  // resolving.
  const dispatchIndirect = dispatchIndirectStart?.started
    ? await until(async () =>
        evaluate(
          page,
          `(async () => {
           const {
             readDispatchIndirectProbe,
             pollDispatchIndirectProbe,
             DISPATCH_INDIRECT,
           } = await import('/engine/gpu-probe.js');
           const { exports, gpu } = globalThis.crcbl;
           const r = readDispatchIndirectProbe({ exports, memory: exports.memory });
           if (
             r.state === DISPATCH_INDIRECT.FAILED ||
             r.state === DISPATCH_INDIRECT.UNDECODABLE
           ) {
             const error = gpu.replayer.takeError();
             return { done: true, state: r.name, error: r.reason || error };
           }
           if (r.state !== DISPATCH_INDIRECT.READY) {
             // Not yet — queue another poll for the loop to replay, and wait.
             pollDispatchIndirectProbe({ exports });
             return null;
           }
           // Ready: read the tally here rather than shipping every word out.
           const word = (at) =>
             (r.bytes[at * 4] |
               (r.bytes[at * 4 + 1] << 8) |
               (r.bytes[at * 4 + 2] << 16) |
               (r.bytes[at * 4 + 3] << 24)) >>> 0;
           const mark = ${PROBE_DISPATCH_INDIRECT_MARK};
           const axisSlots = ${PROBE_DISPATCH_INDIRECT_AXIS_SLOTS};
           const bases = ${JSON.stringify(PROBE_DISPATCH_INDIRECT_BASES)};
           const words = Math.floor(r.bytes.length / 4);
           // Per axis: how many slots from the region's start carry the mark,
           // and the first slot past them that is not still zero. A dispatch of
           // more workgroups than were asked for shows up as the second.
           const counts = [];
           const strays = [];
           for (const base of bases) {
             let count = 0;
             while (count < axisSlots && word(base + count) === mark) count += 1;
             counts.push(count);
             let stray = -1;
             for (let i = count; i < axisSlots && stray < 0; i += 1) {
               if (word(base + i) !== 0) stray = i;
             }
             strays.push(stray);
           }
           // And the slots past the last region, which nothing should touch.
           let tail = -1;
           const after = bases[bases.length - 1] + axisSlots;
           for (let i = after; i < words && tail < 0; i += 1) {
             if (word(i) !== 0) tail = i;
           }
           return {
             done: true,
             state: r.name,
             len: r.bytes.length,
             total: word(0),
             counts,
             strays,
             tail,
             error: gpu.replayer.takeError(),
           };
         })()`
        )
      )
    : null;
  check(
    'AG',
    'wasm encoded the indirect-dispatch setup frame — pipeline, args write, pass, bind, dispatch_indirect, copy, request',
    dispatchIndirectStart?.started === true,
    dispatchIndirectStart?.started
      ? 'the indirect-dispatch-and-read frame is on the stream'
      : 'wasm would not encode it — no device has opened, or another channel is installed'
  );
  check(
    'AG',
    'the browser ran the number of workgroups the args buffer named, not the 1×1×1 decoy at its start',
    dispatchIndirect?.done === true &&
      dispatchIndirect.len === PROBE_DISPATCH_INDIRECT_WORDS * 4 &&
      dispatchIndirect.total === PROBE_DISPATCH_INDIRECT_WORKGROUPS,
    dispatchIndirect?.done !== true
      ? `no indirect-dispatch readback in ${TIMEOUT_MS} ms — the map never resolved or the reply never reached wasm`
      : dispatchIndirect.total === PROBE_DISPATCH_INDIRECT_WORKGROUPS &&
          dispatchIndirect.len === PROBE_DISPATCH_INDIRECT_WORDS * 4
        ? `${dispatchIndirect.total} workgroups ran, the product of ` +
          `[${PROBE_DISPATCH_INDIRECT_COUNTS.join(', ')}] at args offset ` +
          `${PROBE_DISPATCH_INDIRECT_ARGS_OFFSET} and not the 1 the decoy at ` +
          `offset ${PROBE_DISPATCH_INDIRECT_DECOY_OFFSET} asks for`
        : `state ${dispatchIndirect.state}, ${dispatchIndirect.len ?? 0} bytes ` +
          `(expected ${PROBE_DISPATCH_INDIRECT_WORDS * 4}), counter read ` +
          `${dispatchIndirect.total}, expected ${PROBE_DISPATCH_INDIRECT_WORKGROUPS}` +
          `${dispatchIndirect.error ? ` — ${dispatchIndirect.error}` : ''}`
  );
  check(
    'AG',
    'the per-axis tally spells the three workgroup counts the args buffer named, and nothing past them',
    dispatchIndirect?.done === true &&
      JSON.stringify(dispatchIndirect.counts) ===
        JSON.stringify(PROBE_DISPATCH_INDIRECT_COUNTS) &&
      JSON.stringify(dispatchIndirect.strays) ===
        JSON.stringify([-1, -1, -1]) &&
      dispatchIndirect.tail === -1,
    dispatchIndirect?.done !== true
      ? `no indirect-dispatch readback in ${TIMEOUT_MS} ms — the map never resolved or the reply never reached wasm`
      : `read [${(dispatchIndirect.counts ?? []).join(', ')}] against ` +
          `[${PROBE_DISPATCH_INDIRECT_COUNTS.join(', ')}]; ` +
          `first marked slot past each count ${JSON.stringify(dispatchIndirect.strays)} ` +
          `(−1 is none), first non-zero slot past the last region ${dispatchIndirect.tail}` +
          `${dispatchIndirect.error ? ` — ${dispatchIndirect.error}` : ''}`
  );
}
