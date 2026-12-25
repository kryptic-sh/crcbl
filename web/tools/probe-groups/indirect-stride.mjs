// Group Z: indirect draw walking a padded stride.

/**
 * @param {object} ctx Shared driver helpers from `probe-groups.mjs`.
 */
export async function runIndirectStride(ctx) {
  const { page, evaluate, until, check, group, TIMEOUT_MS } = ctx;

  // **THE INDIRECT-DRAW GATE, AND THE ONLY EVIDENCE ANYWHERE FOR
  // `Capability::IndirectArgumentPaddedStride` ON THIS BACKEND.**
  // Group T proved a direct `draw` overwrites a clear. This proves a
  // `drawIndexedIndirect` — the live 3D-forward geometry path — puts exactly the
  // same pixels there: wasm records the same fullscreen-triangle pipeline, fills
  // an index buffer with `[0,1,2,0]` and an indirect-args buffer with THREE
  // argument structures via `write_buffer`, clears the texture blue, binds the
  // pipeline and index buffer, and records `drawIndexedIndirect` reading TWO of
  // them at a PADDED stride of two structures; the page loop replays it, which
  // means `gpu-replay.js` unrolling the draw into one `drawIndirect` per
  // structure at `offset + i * stride`; and the bytes that come back are the red
  // draw colour, every pixel — not the blue clear.
  //
  // WHICH STRUCTURE DRAWS IS THE WHOLE CHECK. The first structure draws nothing
  // and so does the decoy sitting one *tight* stride in; only the structure the
  // padded stride reaches has the triangle's three indices. So blue is left by a
  // stub that skips the draw, by a replayer that walked the arguments tightly,
  // and by one that ignored the draw count — and red is left only by an indirect
  // draw that rasterised from the offset it was told to. `crcbl_webgpu::probe`'s
  // `PROBE_INDIRECT_DRAW_ARGS_BYTES` is where that layout is written and asserted.
  // `gpu-replay.mjs` cannot reach this for group S's reason: only a real device
  // reads args from a buffer and rasterises.
  group(
    'Z — an indirect draw walking a padded stride is read back as the draw colour, not the clear'
  );

  const PROBE_INDIRECT_DRAW_PIXELS = 64 * 64;
  const PROBE_INDIRECT_DRAW_COLOR_BYTES = [255, 0, 0, 255];
  const PROBE_INDIRECT_DRAW_CLEAR_BYTES = [64, 128, 191, 255];

  const indirectStart = await evaluate(
    page,
    `(async () => {
     const { startIndirectProbe } = await import('/engine/gpu-probe.js');
     const { exports } = globalThis.crcbl;
     return { started: startIndirectProbe({ exports }) };
   })()`
  );
  // Poll across frames exactly as group T does: the page's rAF loop replays the
  // poll and delivers its reply between these evaluations, and each evaluation
  // drains what has arrived, then queues another poll while the map is still
  // resolving. `readIndirectProbe` drains first, so a reply delivered since the
  // last frame is absorbed before another poll is queued.
  const indirect = indirectStart?.started
    ? await until(async () =>
        evaluate(
          page,
          `(async () => {
           const { readIndirectProbe, pollIndirectProbe, INDIRECT_DRAW } =
             await import('/engine/gpu-probe.js');
           const { exports, gpu } = globalThis.crcbl;
           const r = readIndirectProbe({ exports, memory: exports.memory });
           if (r.state === INDIRECT_DRAW.FAILED || r.state === INDIRECT_DRAW.UNDECODABLE) {
             const error = gpu.replayer.takeError();
             return { done: true, state: r.name, error: r.reason || error };
           }
           if (r.state !== INDIRECT_DRAW.READY) {
             // Not yet — queue another poll for the loop to replay, and wait.
             pollIndirectProbe({ exports });
             return null;
           }
           // Ready: check every pixel here rather than shipping 16384 numbers
           // out. \`want\` is the fragment's constant red; the clear beneath it
           // was blue, so a texel still blue is an indirect draw that did not
           // happen — or one that read its second argument structure somewhere
           // other than where the padded stride put it.
           const want = ${JSON.stringify(PROBE_INDIRECT_DRAW_COLOR_BYTES)};
           let allMatch = r.bytes.length === ${PROBE_INDIRECT_DRAW_PIXELS} * 4;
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
    'Z',
    'wasm encoded the indirect setup frame — pipeline, args and index writes, clear, bind, indirect draw, copy, request',
    indirectStart?.started === true,
    indirectStart?.started
      ? 'the indirect-draw-and-read frame is on the stream'
      : 'wasm would not encode it — no device has opened, or another channel is installed'
  );
  check(
    'Z',
    'the indirect-drawn pixels came back as the draw colour, not the clear, every one — so the draw read its second argument structure at the padded stride',
    indirect?.done === true &&
      indirect.allMatch === true &&
      indirect.len === PROBE_INDIRECT_DRAW_PIXELS * 4,
    indirect?.done !== true
      ? `no indirect readback in ${TIMEOUT_MS} ms — the map never resolved or the reply never reached wasm`
      : indirect.allMatch
        ? `${indirect.len} bytes, every texel [${PROBE_INDIRECT_DRAW_COLOR_BYTES.join(', ')}] (red), not the clear [${PROBE_INDIRECT_DRAW_CLEAR_BYTES.join(', ')}] (blue)`
        : `state ${indirect.state}, ${indirect.len ?? 0} bytes, ` +
          `first wrong at byte ${indirect.firstWrong} (sample ${JSON.stringify(indirect.sample)} ` +
          `against [${PROBE_INDIRECT_DRAW_COLOR_BYTES.join(', ')}]; the clear was [${PROBE_INDIRECT_DRAW_CLEAR_BYTES.join(', ')}])` +
          `${indirect.error ? ` — ${indirect.error}` : ''}`
  );
}
