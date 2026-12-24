# The browser leak check fails on rings that fill late

2026-09-02

Group I of `web/tools/browser-e2e.mjs` calls a resource kind a leak when its
live count is higher in every one of `WINDOWS` readings, taken `FRAMES_WATCHED`
frames apart. A bounded resource still filling its ring across those readings
looks the same, and it has failed green code more than once: lantern's on-demand
readbacks went 2, 4, 5, 6 on 2026-09-02. The history is in
[the browser notes](../notes/browser.md) (_The browser leak check watches
occupancy, not just totals_).

Adding a reading is not the fix: each new window only moves the race, and
`WINDOWS` is already one larger than the demos should need.

Options:

- **A per-kind bound reported by the engine**, so occupancy under the bound
  passes. `Replayer#liveObjects` (`web/engine/gpu-replay.js`) reports totals
  only, so this changes the stream contract.
- **Judge size as well as direction:** fail on a count that rises in every
  window and by at least the window's size. No contract change; a slow leak
  under that rate passes.
