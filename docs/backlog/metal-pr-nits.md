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
- `device/support.rs`, `PipelineStatisticsQuery`: "exactly as `OcclusionQuery`
  above does and for the same reason" is wrong, as that arm answers
  `Support::No`. Drop the comparison.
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

## From #105 (slice N11)

- `docs/plan/file-splits-native-gpu.md`, the `mtl` row: four module sizes were
  taken before the trait docs were split from the bodies. `wc -l` gives `draws`
  501, `queries` 515, `compute` 269 and `bindings` 292.
- `docs/backlog/ci-flaky-tests.md`, the grass price test: "with that wait in
  place" names no wait. Say it is the wait for the GPU from pull request #106,
  link [the item on it](gpu-metal-query-reads-do-not-wait.md) or, once #106
  deletes that, name the fix, and add that the test passes when run alone.
- `crates/crcbl-mtl/src/command.rs`:
  - `reset_query_set` says it is recorded outside a pass "like every other
    command". Draws and dispatches are not. The text before the split said
    "every other command that needs the blit encoder" and named the same check
    in `crcbl_hal::null`; put that back on the trait method.
  - `resolve_query_set` says "neither call's bounds" and "a rule the copy does
    not" without naming the two calls any more, the blit copy and the counter
    resolve.
  - `bind_index_buffer` lost its pointer to `crcbl_mtl::draw`, which argues both
    of its rules.
  - The docs of `resolve_query_set` and `reset_query_set` repeat parts of their
    `_impl` docs in `command/queries.rs`. Keep each fact in one of the two.
- `crates/crcbl-mtl/src/command/draws.rs`: `draw_mesh_tasks_impl` starts with
  the sizes Metal wants "beside them"; "them" was `x`, `y` and `z`, which stayed
  on the trait method.
