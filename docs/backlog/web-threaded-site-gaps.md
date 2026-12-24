# Threaded browser builds: what only horde and Linux Chrome check

2026-08-30

- **Only horde's demo is driven on a threaded site.** The six demos that existed
  on 2026-08-23 were checked there by hand, and nothing re-checks them.
- **The threaded gates run on Linux only** (`threaded wasm gates (linux)`,
  headless Chrome); Firefox, WebKit, macOS and Windows are untried (not checked
  since 2026-08-30).
- `web/tools/check-exports.mjs` runs on each demo's artifact, not on the gate's
  wasm, and does not read `web/jobs/main.js`. Its `+mutable-globals` assert
  could not be made to fail by any flag tried (not checked since 2026-08-30).
- The loader's `setInterval` drain never stops: `crcblWorkers.stop` has no
  caller.
- A host that announces workers it cannot deliver leaves the queue growing (not
  checked since 2026-08-30).
- `DEFAULT_WORKERS` is a guess and `WORKER_STACK_BYTES` is unmeasured (not
  checked since 2026-08-23).
- horde and breach pass a page's request to `Options::default` through a
  process-global static. The recorded trigger for an argument on
  `WebPending::request` instead, a second sample configured from a page, has
  fired (`REQUESTED_MAP`).
