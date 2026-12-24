# Debug overlay: entity selection and netgraph gaps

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
  `web/tools/check-exports.mjs` refuses ([a call](dependency-calls.md)).

## Netgraph

`crcbl::lan::netgraph` is built; its module docs hold the decisions.

- **The Steam path has no figures:** `SteamTransport` has no `link_stats`. It is
  FFI work (`GetConnectionRealTimeStatus`, the struct's layout and drift check,
  the fake library) and needs a mapping: Steam reports no round-trip deviation
  or resend count, and zero for either would read as a perfect link.
- Bandwidth is a number, not a graph. A `net` console command was declined (a
  second renderer of the panel).
- The graph was never seen on screen, every figure was checked over loopback or
  scripted links, towers' waiting-on-a-join branch is untested, and nobody has
  read `towers --serve`'s per-player lines in a terminal.

## Appearance

No record says anyone has checked the panel's picture (not checked since
2026-08-20): every golden turns it off, since frame times differ by machine. A
flag that pins the figures, or a golden that masks them, would allow one.

## Debug draw layer

- **No world-anchored text.** `debug_draw` draws lines, boxes, spheres and
  frusta; text needs a second pipeline over the UI's `FontAtlas`, a home for its
  upload both can reach, and a choice of fixed pixel size or scaling with
  distance. It blocks overlays that name a thing in the world.
- `r_debug_draw` is one bit. A category per append, filtered in `begin_frame`,
  once somebody wants one system's lines without another's (`apps/tumble` and
  the editor append).
- **No test holds `depth_write: false`**, and one can now: the editor records
  its ground grid after this pass and depth-tested against the scene, so a
  segment that wrote depth would hide the grid behind it.
- Not timed in a browser, though tumble gives it something to draw.
