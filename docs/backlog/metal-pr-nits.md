# Metal pull requests: nits still to fix

2026-12-28

Small points from reviewing Metal pull requests. None is about behaviour.
Whoever next edits one of these files fixes its points and deletes them here.

## From #115 (stale comments, second round)

- `device/seam.rs` and `device/support.rs`: the hardware history in the query
  proof comments belongs in `docs/metal-local-baseline.md` or
  `docs/backends.md`, with a link.

## From #119 (the points of #115, settled)

- `device/tests/raster.rs`, on
  `a_triangle_draw_into_a_bgra_target_paints_the_same_image`: "whose answer is
  recorded below", but the answer is gone. Say that the render-target format was
  ruled out as the cause.
- `crates/crcbl/tests/hal_seam_e2e/bindings.rs`, `exercise_update_bind_group`:
  "copied the values onto the encoder and will not see the write" holds for flat
  bindings only.
- `crates/crcbl/tests/mesh_e2e/area_light.rs`, on `forward_pass_prices`: "only
  while the price tests it names run, but nothing else" is garbled. Say "While a
  price test it names runs, `.config/nextest.toml` keeps the suite's other tests
  off the machine, but nothing else".
- `docs/backends.md`, "What was owed to CI": the sentence on where the finding
  came from repeats the start of "The finding". Drop it.
- `crcbl-hal/src/capability.rs`, the `GpuClock` comment in the tests: the names
  lack backticks.
