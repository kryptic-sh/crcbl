# Ranged and flat-dispatch draws: left unverified

2026-09-29

The design is in [the rendering notes](../notes/rendering.md) (_Flat task
dispatch per pass_).

- Not run with over 65,535 chunks in one segment (no scene holds 2.1 million
  pairs), and removing the compaction barrier turns no test red: no device here
  runs the task stage with subgroups under 32.
- The lane decode's divide and the per-workgroup binary search were not priced
  (64 `TASK_LANES` was tried and declined); `draw-starts` is now the mesh tail's
  largest scan (0.052 ms at 938 buckets), not profiled.
- MSL's object function copies the whole payload from every thread; it has run
  on no Metal device.
- Single-sided, the task path and `meshMain` drew `task_chunks.rs`'s field 29
  bytes apart, cause not traced; both stages have computed their outputs alike
  since e264f3d2, and it was not measured again.
- The price test's `record` includes the GPU wait (`query_results`), and
  `draw-args` and `draw-starts` are not among its `PRICED` passes.
- Without mesh shaders, radv and lavapipe are unmeasured.
