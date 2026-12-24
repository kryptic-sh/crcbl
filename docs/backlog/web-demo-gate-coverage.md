# Browser gates: what no operating system or demo covers

2026-08-20

- **No demo gate runs on Windows in CI:** a GPU-less runner has no adapter, and
  SwiftShader's canvas reads back uninitialised. Real input, touch, focus and
  the visible canvas are untested there; a hand run on an RX 7900 XTX on
  2026-11-02 passed. It takes a runner with a GPU.
- **`probe-windows` excuses groups X, Y, Z and AA** for that canvas fault. X and
  Y read a canvas back; Z and AA are only stranded behind X on the one queue, so
  giving the canvas groups their own device, or running them last, would recover
  those two. A hand run on hardware passed all of them.
- **`probe-macos` is off** (`if: false`), for
  [quarry stopping on a Mac](web-quarry-stops-drawing-on-mac.md).
- **Only breakout, flappy and hud hold the canvas encode** (group G, a
  `backdrop` row). One shared `context.configure` covers the sRGB bug for all;
  end-to-end output of the other demos would need a readback exported to JS.
- A `check` whose `until` runs out burns the poll ceiling, and a later
  frame-sampling check then fails too. Read the slowest-check line: the one at
  the ceiling is the cause.
- **No gate measures a browser's frame rate** under `requestAnimationFrame`, so
  the pacing and frame-limit grid is unchecked there.
- **The browser's fullscreen path is never driven:** no check sends F11 or calls
  `requestFullscreen`; it needs `Browser.setPermission` or a headed run.
- **No visual baseline for the site's own pages:** the gate captures the canvas
  only, so a template or stylesheet change that breaks the layout passes.
- **No gate asserts anything about audio**, on any demo. `demo.js` exposes an
  `audio` stat (render rate, underruns); first establish whether a page with no
  user gesture can start its `AudioContext` under CDP.
- **A null adapter's page message is never read:** `gpu-replay.mjs` tests the
  replayer with one, but no browser gate serves it and reads the banner
  `demo.js` shows.
- Probe group X, run on a hardware adapter under Xvfb, fails instead of refusing
  to run and saying why (`run-probe-e2e.sh`'s header documents it; not checked
  since 2026-08-23).
- The budgets' `TAP_INTERVAL_MS` is not scaled with a slow page (no demo with a
  `touch` row is slow), and no red run has shown the scaled second heartbeat
  wait.
