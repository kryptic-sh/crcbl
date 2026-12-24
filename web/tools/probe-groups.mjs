// The `crcbl-webgpu` seam groups, and nothing else.
//
// The letters are allocation order rather than run order: AC, AD and AE run
// between W and X, where a group that reads bytes back has to sit on a platform
// whose canvas readback strands everything queued behind it. Each one's own
// comment says why.
//
// **THE ONLY GATE THAT DRIVES THIS SEAM COMMAND BY COMMAND.** Everything else
// about the command stream is checked without a browser: `stream-decode.mjs`
// decodes the fixture Rust commits, `reply-encode.mjs` re-encodes the replies
// Rust reads, `stream-transport.mjs` drives the ABI against a synthetic
// `WebAssembly.Memory`, and `gpu-replay.mjs` runs the replayer against a
// `navigator.gpu` that is not one. **None of them can call the real thing**,
// which is exactly what these groups do: a command encoded in wasm reaches
// `navigator.gpu`, what the browser answers gets back into wasm through the
// reply channel, a device actually opens on the adapter that answer named, real
// resources are made on it — and from S onward the bytes come back and their
// *values* are compared.
//
// The other two browser gates ask different questions of the same backend, and
// neither can be asked one command at a time: `web/run-browser-e2e.sh` boots a
// demo and reads its canvas, and `web/run-render-harness-e2e.sh` drives whole
// golden scenes through it and compares the frames against the images the native
// suites compare against.
//
// Every claim is corroborated against something the page can see for itself: the
// adapter's name and features against `navigator.gpu`, the device's against a
// device the page opens with the same descriptor, the pixels against the colour
// the command asked for. A check that only read back what wasm sent would prove
// the transport and nothing else, and the transport already has a node suite.
//
// WHERE THEY RUN. `web/probe/` — a page with no engine on it, which is the whole
// condition the probe has: it installs its own `StreamChannel`, a page has
// exactly one, so nothing else may have claimed it. That page also owns the
// pump, so "the loop replayed it" in the group modules means the page's own
// drain→replay→deliver over `gpu-transport.js` and the shared `Replayer`, on its
// own `requestAnimationFrame` frames. `web/tools/probe-e2e.mjs` is the driver
// that loads the page and calls this.
//
// **ONE CHECK FROM THE ORIGINAL SET IS NOT HERE.** Group G used to end with "the
// demo kept running with a channel installed under it", read off `crcbl.status()`
// — a claim about a channel being invisible to an engine running underneath it.
// There is no engine on the probe page and therefore nothing that could notice,
// so the check is dropped rather than reworded into one that asserts less than it
// says. Groups A–F of `web/tools/browser-e2e.mjs` are what still drive a demo
// through this backend.
//
// It exports one function and holds no state of its own: the driver owns the
// browser, the page and the check list, and hands them in.

import { runSession } from './probe-groups/session.mjs';
import { runResources } from './probe-groups/resources.mjs';
import { runPipelines } from './probe-groups/pipelines.mjs';
import { runPasses } from './probe-groups/passes.mjs';
import { runTransfers } from './probe-groups/transfers.mjs';
import { runAttachments } from './probe-groups/attachments.mjs';
import { runQueries } from './probe-groups/queries.mjs';
import { runDrawFeatures } from './probe-groups/draw-features.mjs';
import { runSampling } from './probe-groups/sampling.mjs';
import { runSwapchain } from './probe-groups/swapchain.mjs';
import { runIndirectStride } from './probe-groups/indirect-stride.mjs';
import { runDepthReadback } from './probe-groups/depth-readback.mjs';
import { runParity } from './probe-groups/parity.mjs';

/**
 * Runs every `crcbl-webgpu` seam group against an already-loaded probe page.
 *
 * The caller owns the browser and the tally; this owns what is asserted. Each
 * dependency is passed rather than imported so that the driver's `check` is the
 * one counting, which is what makes "how many checks ran" a number the driver
 * can print and a script can guard.
 *
 * @param {object} deps
 * @param {object} deps.page a connected DevTools page, for `evaluate`
 * @param {(page: object, expression: string) => Promise<any>} deps.evaluate
 * @param {(probe: () => Promise<any>) => Promise<any>} deps.until polls to a
 *   deadline and answers `null` when it passes
 * @param {(group: string, name: string, ok: any, detail?: string) => boolean}
 *   deps.check
 * @param {(name: string) => void} deps.group
 * @param {number} deps.TIMEOUT_MS what `until` gives up after, for the messages
 */
export async function runProbeGroups({
  page,
  evaluate,
  until,
  check,
  group,
  TIMEOUT_MS,
}) {
  const ctx = { page, evaluate, until, check, group, TIMEOUT_MS };

  await runSession(ctx);
  await runResources(ctx);
  await runPipelines(ctx);
  await runPasses(ctx);
  await runTransfers(ctx);
  await runAttachments(ctx);
  await runQueries(ctx);
  await runDrawFeatures(ctx);
  await runSampling(ctx);
  await runSwapchain(ctx);
  await runIndirectStride(ctx);
  await runDepthReadback(ctx);
  await runParity(ctx);
}
