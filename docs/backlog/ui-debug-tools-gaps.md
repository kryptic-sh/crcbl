# Debug overlay: what entity selection does not do

2026-10-05

The F3 panel's entity selection and per-system tick times are built in the
sandbox (`apps/sandbox/src/scene.rs`). Nothing here is requested.

- No picking by clicking in the world (the sandbox casts no ray), and no editing
  of a field (read-only by decision; an edit would want the `FieldEdit` path of
  `Ui::inspector`).
- Selection is in the sandbox only. A second sample wanting it, or a second ECS
  world in a panel, is the trigger to move it and `SystemTimes` into `crcbl`.
- It names entities of the sandbox's own scene, never the `--host` server
  world's, and server worlds (`crcbl-server`'s `Host`) stay untimed: no panel
  reads them.
- A browser build's panel says `untimed`: `MonotonicTime` reads `Instant`, which
  panics on `wasm32-unknown-unknown`, and a `performance.now()` import is one
  `web/tools/check-exports.mjs` refuses. Adding it is its own decision.
