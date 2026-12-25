// Groups X–Y: presented canvas frame and reconfigured swapchain.

/**
 * @param {object} ctx Shared driver helpers from `probe-groups.mjs`.
 */
export async function runSwapchain(ctx) {
  const { page, evaluate, until, check, group, TIMEOUT_MS } = ctx;

  // **THE PRESENT GATE, AND THE FIRST THAT PROVES THE REAL CANVAS-CONTEXT PATH.**
  // Every gate before this rendered into a texture this replayer created; this one
  // renders into the frame a *canvas* handed back. wasm records a surface on the
  // a dedicated OffscreenCanvas the probe owns (see below), a swapchain
  // configured on it (a `configure` with COPY_SRC in the usage), an acquire
  // (`getCurrentTexture`), a pass that clears the acquired view, a copy of that
  // frame into a host buffer, a submit, a present (a no-op the browser composites
  // on rAF), and a readback; the page loop replays it; and the 16384 bytes that
  // come back are asserted against the clear colour, every pixel. A stub that
  // skipped the configure/acquire/render leaves a black/zero canvas and fails
  // here; only the real path — `context.configure`, `getCurrentTexture`, render,
  // `copyTextureToBuffer` off the acquired texture — leaves the colour.
  // `gpu-replay.mjs` cannot reach this: only a real browser has a canvas context.
  //
  // **AND THE SWAPCHAIN IT ASKS FOR IS sRGB, WHICH IS THE OTHER HALF OF THIS
  // GATE.** `GPUCanvasConfiguration.format` refuses an `-srgb` format outright, so
  // the page has to configure the base format, name the counterpart in
  // `viewFormats`, and create the acquired frame's view in it; skip either half
  // and the frame is written unencoded. That is not a subtle difference — every
  // pass above the seam writes display-referred values and leaves the encode to
  // the hardware, so an unencoded frame is the whole picture a transfer function
  // too dark, which is what the demo site shipped. The colour below is what
  // catches it: red is a fixed point of the sRGB encode and reads back identically
  // either way, so this probe clears to mid-tones instead and the two outcomes
  // share no component.
  group('X — a presented canvas frame is read back as the render colour');

  const PROBE_PRESENT_PIXELS = 64 * 64;
  // `crates/crcbl-webgpu/src/probe.rs`'s `PROBE_PRESENT_COLOR_BYTES` — the sRGB
  // encode of its `PROBE_PRESENT_COLOR`, `(0.25, 0.75, 0.125, 1.0)`. Spelled out
  // here rather than imported, as every expected value in this file is.
  const PROBE_PRESENT_COLOR_BYTES = [137, 225, 99, 255];
  // The same colour a LINEAR target would hold — `round(u * 255)` per component.
  // Not expected: it is the specific wrong answer, so the failure detail can say
  // "unencoded" rather than only "unequal".
  const PROBE_PRESENT_UNENCODED_BYTES = [64, 191, 32, 255];
  // `PROBE_PRESENT_COLOR_TOLERANCE`. The hardware evaluates the transfer function
  // and the specification fixes neither its precision nor its rounding — 0.75
  // encodes to 224.61, a tenth of a level from a byte boundary — so the window is
  // two levels wide. The nearest thing it must still separate is 34 levels away.
  const PROBE_PRESENT_TOLERANCE = 2;

  const presentStart = await evaluate(
    page,
    `(async () => {
     const { startPresentProbe } = await import('/engine/gpu-probe.js');
     const { exports, gpu } = globalThis.crcbl;
     // The present probe needs a canvas IT owns. The page's own canvas is the
     // one group H resolved a surface against, and configuring it here would
     // collide over the single GPUCanvasContext an element has — two devices
     // cannot configure one canvas, and they disagree on its preferred format
     // besides. So register a dedicated 64x64 OffscreenCanvas in the very
     // registry the replayer reads (gpu.canvases is that Map) and point the
     // probe at it: its device configures a context nothing else touches. The
     // page keeps canvas 1.
     const PRESENT_CANVAS_ID = 0x50;
     if (!gpu.canvases.has(PRESENT_CANVAS_ID)) {
       gpu.canvases.set(PRESENT_CANVAS_ID, new OffscreenCanvas(64, 64));
     }
     return {
       started: startPresentProbe({ exports, canvasId: PRESENT_CANVAS_ID }),
     };
   })()`
  );
  // Poll across frames exactly as the draw gate does: the page's rAF loop replays
  // the poll and delivers its reply between these evaluations. `readPresentProbe`
  // drains first, so a reply delivered since the last frame is absorbed before
  // another poll is queued.
  const present = presentStart?.started
    ? await until(async () =>
        evaluate(
          page,
          `(async () => {
           const { readPresentProbe, pollPresentProbe, PRESENT } =
             await import('/engine/gpu-probe.js');
           const { exports, gpu } = globalThis.crcbl;
           const r = readPresentProbe({ exports, memory: exports.memory });
           if (r.state === PRESENT.FAILED || r.state === PRESENT.UNDECODABLE) {
             const error = gpu.replayer.takeError();
             return { done: true, state: r.name, error: r.reason || error };
           }
           if (r.state !== PRESENT.READY) {
             // Not yet — queue another poll for the loop to replay, and wait.
             pollPresentProbe({ exports });
             return null;
           }
           // Ready: check every pixel here rather than shipping 16384 numbers
           // out. \`want\` is the sRGB encode of the colour the pass cleared the
           // acquired frame to; a black/zero texel is a canvas path that did not
           // run, and \`unencoded\` is the same clear written into a linear target.
           const want = ${JSON.stringify(PROBE_PRESENT_COLOR_BYTES)};
           const unencoded = ${JSON.stringify(PROBE_PRESENT_UNENCODED_BYTES)};
           const tolerance = ${PROBE_PRESENT_TOLERANCE};
           let allMatch = r.bytes.length === ${PROBE_PRESENT_PIXELS} * 4;
           let firstWrong = -1;
           for (let i = 0; i < r.bytes.length && allMatch; i += 1) {
             if (Math.abs(r.bytes[i] - want[i % 4]) > tolerance) {
               allMatch = false;
               firstWrong = i;
             }
           }
           // Whether the frame that came back is the LINEAR one, checked on the
           // first texel only: that is the difference between "the canvas path is
           // broken" and "the canvas path ran and skipped the sRGB encode", and a
           // gate that cannot say which sends the next reader to the wrong half.
           const wasUnencoded =
             r.bytes.length >= 4 &&
             [0, 1, 2, 3].every(
               (c) => Math.abs(r.bytes[c] - unencoded[c]) <= tolerance
             );
           return {
             done: true,
             state: r.name,
             len: r.bytes.length,
             allMatch,
             firstWrong,
             wasUnencoded,
             // The first two texels, for a failure message a human can read.
             sample: [...r.bytes.slice(0, 8)],
             error: gpu.replayer.takeError(),
           };
         })()`
        )
      )
    : null;
  check(
    'X',
    'wasm encoded the present setup frame — surface, swapchain, acquire, clear, copy, present, request',
    presentStart?.started === true,
    presentStart?.started
      ? 'the present-and-read frame is on the stream'
      : 'wasm would not encode it — no device has opened, or another channel is installed'
  );
  check(
    'X',
    'the presented canvas frame came back from memory sRGB-encoded as the render colour, every pixel',
    present?.done === true &&
      present.allMatch === true &&
      present.len === PROBE_PRESENT_PIXELS * 4,
    present?.done !== true
      ? `no present readback in ${TIMEOUT_MS} ms — the map never resolved or the reply never reached wasm`
      : present.allMatch
        ? `${present.len} bytes, every texel [${PROBE_PRESENT_COLOR_BYTES.join(', ')}] (the sRGB encode of the clear) from the acquired canvas frame`
        : `state ${present.state}, ${present.len ?? 0} bytes, ` +
          `first wrong at byte ${present.firstWrong} (sample ${JSON.stringify(present.sample)} ` +
          `against [${PROBE_PRESENT_COLOR_BYTES.join(', ')}] ±${PROBE_PRESENT_TOLERANCE})` +
          (present.wasUnencoded
            ? ` — THE FRAME CAME BACK UNENCODED, [${PROBE_PRESENT_UNENCODED_BYTES.join(', ')}]: ` +
              'the canvas was configured without its -srgb viewFormat, or the acquired ' +
              'frame was viewed in the base format, and every frame it presents is a ' +
              'transfer function too dark'
            : '') +
          `${present.error ? ` — ${present.error}` : ''}`
  );

  // **THE RECONFIGURE GATE.** Group X proved a presented canvas frame reads back
  // as the render colour; this one proves a swapchain reconfigured in place takes
  // the NEW format. wasm creates the swapchain `Rgba8Unorm`, reconfigures it
  // `Bgra8Unorm`, then acquires, clears red, copies out and reads back on its own
  // dedicated OffscreenCanvas. Red in an `Rgba8Unorm` frame reads back as
  // [255, 0, 0, 255]; red in a `Bgra8Unorm` frame reads back in BGRA byte order as
  // [0, 0, 255, 255]. Asserting the latter is the proof the reconfigure actually
  // re-ran `context.configure` with the new format — a stub that skipped it leaves
  // the swapchain `Rgba8Unorm` and fails here. `gpu-replay.mjs` cannot reach this:
  // only a real browser has a canvas context.
  group('Y — a reconfigured swapchain presents in the new format');

  const PROBE_RECONFIGURE_PIXELS = 64 * 64;
  const PROBE_RECONFIGURE_COLOR_BYTES = [153, 102, 51, 255];

  const reconfigStart = await evaluate(
    page,
    `(async () => {
     const { startReconfigureProbe } = await import('/engine/gpu-probe.js');
     const { exports, gpu } = globalThis.crcbl;
     // Its own canvas, for group X's reason: configuring a canvas the page or
     // the present probe already drives collides over the one GPUCanvasContext.
     // A fresh 64x64 OffscreenCanvas under a fresh id, distinct from the present
     // probe's 0x50, so both gates can run in the one page.
     const RECONFIGURE_CANVAS_ID = 0x51;
     if (!gpu.canvases.has(RECONFIGURE_CANVAS_ID)) {
       gpu.canvases.set(RECONFIGURE_CANVAS_ID, new OffscreenCanvas(64, 64));
     }
     return {
       started: startReconfigureProbe({ exports, canvasId: RECONFIGURE_CANVAS_ID }),
     };
   })()`
  );
  // Poll across frames exactly as the present gate does: the page's rAF loop
  // replays the poll and delivers its reply between these evaluations.
  const reconfig = reconfigStart?.started
    ? await until(async () =>
        evaluate(
          page,
          `(async () => {
           const { readReconfigureProbe, pollReconfigureProbe, RECONFIGURE } =
             await import('/engine/gpu-probe.js');
           const { exports, gpu } = globalThis.crcbl;
           const r = readReconfigureProbe({ exports, memory: exports.memory });
           if (r.state === RECONFIGURE.FAILED || r.state === RECONFIGURE.UNDECODABLE) {
             const error = gpu.replayer.takeError();
             return { done: true, state: r.name, error: r.reason || error };
           }
           if (r.state !== RECONFIGURE.READY) {
             // Not yet — queue another poll for the loop to replay, and wait.
             pollReconfigureProbe({ exports });
             return null;
           }
           // Ready: check every pixel here rather than shipping 16384 numbers
           // out. \`want\` is the BGRA red the reconfigured (bgra8unorm) frame
           // holds; an rgba8unorm frame that skipped the reconfigure reads back
           // [255, 0, 0, 255] and fails.
           const want = ${JSON.stringify(PROBE_RECONFIGURE_COLOR_BYTES)};
           let allMatch = r.bytes.length === ${PROBE_RECONFIGURE_PIXELS} * 4;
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
    'Y',
    'wasm encoded the reconfigure setup frame — surface, swapchain, reconfigure, acquire, clear, copy, present, request',
    reconfigStart?.started === true,
    reconfigStart?.started
      ? 'the reconfigure-and-read frame is on the stream'
      : 'wasm would not encode it — no device has opened, or another channel is installed'
  );
  check(
    'Y',
    'the reconfigured canvas frame came back in the new format, every pixel',
    reconfig?.done === true &&
      reconfig.allMatch === true &&
      reconfig.len === PROBE_RECONFIGURE_PIXELS * 4,
    reconfig?.done !== true
      ? `no reconfigure readback in ${TIMEOUT_MS} ms — the map never resolved or the reply never reached wasm`
      : reconfig.allMatch
        ? `${reconfig.len} bytes, every texel [${PROBE_RECONFIGURE_COLOR_BYTES.join(', ')}] (bgra 0.2/0.4/0.6) from the reconfigured canvas frame`
        : `state ${reconfig.state}, ${reconfig.len ?? 0} bytes, ` +
          `first wrong at byte ${reconfig.firstWrong} (sample ${JSON.stringify(reconfig.sample)} ` +
          `against [${PROBE_RECONFIGURE_COLOR_BYTES.join(', ')}])` +
          `${reconfig.error ? ` — ${reconfig.error}` : ''}`
  );
}
