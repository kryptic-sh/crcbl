// The page's half of the probes: the round trip, driven end to end.
//
// `crates/crcbl-webgpu/src/probe.rs` is the contract — the exports, the state
// codes, and why the module exists at all. The short version: everything else
// about this format is checked without a browser, against a committed fixture
// and a synthetic `WebAssembly.Memory`, and **none of that can call
// `navigator.gpu`**. Only a real browser can, so there has to be something a
// real browser can be told to run. This is it, and `web/tools/browser-e2e.mjs`
// is what tells it to.
//
// NOTHING IMPORTS THIS AT RUNTIME, and that is not an oversight. No demo drives
// the probe: the engine has no WebGPU backend yet, so the channel it installs is
// the only one in the page, and the moment a backend installs its own this file
// and the Rust module behind it both go. It ships with the site because the gate
// loads it from the demo's own origin, in the demo's own page, next to the demo's
// own wasm instance — a copy pasted into the driver would be testing the driver.
//
// NOTHING HERE MOVES A BYTE ACROSS THE SEAM, and that is the whole shape of
// this file. `web/engine/demo.js`'s frame loop drains the command stream,
// replays it and hands the replies back — one drain and one delivery for the
// page, in `pumpGpu`. There is one channel and one buffer behind it, so a
// second drain here would take commands that loop never sees and a second
// delivery would offer bytes its replayer has already cleared.
//
// So these functions ask wasm to *encode* something and read where it has got
// to, and everything in between belongs to the loop: what a frame carried, when
// it was replayed, what the replayer holds. `globalThis.crcbl.gpu` on a demo
// page is where the loop reports all three.
//
// This is also why there is no ordering rule left to obey. The version of this
// file that drained had to do its request and its drain in one uninterruptible
// run, because the demo's loop was a competitor for the same buffer; with one
// drainer there is no race to lose, and an `await` between any two calls
// re-exported below costs nothing but time.

export * from './gpu-probe/adapter.js';
export * from './gpu-probe/device.js';
export * from './gpu-probe/surface-caps.js';
export * from './gpu-probe/resources.js';
export * from './gpu-probe/pipelines.js';
export * from './gpu-probe/readback.js';
export * from './gpu-probe/draw.js';
export * from './gpu-probe/dispatch.js';
export * from './gpu-probe/dispatch-indirect.js';
export * from './gpu-probe/copy-chain.js';
export * from './gpu-probe/fill.js';
export * from './gpu-probe/present.js';
export * from './gpu-probe/reconfigure.js';
export * from './gpu-probe/indirect-draw.js';
export * from './gpu-probe/depth.js';
export * from './gpu-probe/stencil.js';
export * from './gpu-probe/msaa.js';
export * from './gpu-probe/occlusion.js';
export * from './gpu-probe/timestamp.js';
export * from './gpu-probe/pass-span.js';
export * from './gpu-probe/clamp.js';
export * from './gpu-probe/first-instance.js';
export * from './gpu-probe/texture-sample.js';
export * from './gpu-probe/bc-sample.js';
export * from './gpu-probe/parity.js';
