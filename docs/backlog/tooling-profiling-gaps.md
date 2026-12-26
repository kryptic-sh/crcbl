# Profiling: baselines, spans, scenarios and perf rows

2026-08-27

The rules and the numbered missing pieces code cites are in
[the tooling notes](../tooling.md) (the
[profiling](../tooling.md#what-the-deleted-profiling-plan-left-behind-2026-09-24)
record). `crcbl bench` has `jobs`, `phys` and `ecs`.

- **Baselines and a failing gate** (P8, scheduled next on 2026-08-30):
  `crcbl bench` writes pass timings and scenario metrics to a per-machine file,
  and `--compare` flags a metric past its threshold (the
  [profiler](../plan/profiler.md) plan, P3). Nothing fails today when a rung
  doubles a pass's cost.
- **No `bench --trace`**: a game's capture exports a Chrome trace, a bench run
  does not.
- **Memory accounting** and its panel row (P9).
- **No spans** in `crcbl-jobs` (no `crcbl-core` edge yet), ECS schedule, physics
  or asset upload, nor around the render graph's build, compile, execute and
  submit; no render CPU benchmark.
- **Sample-owned device scenarios** (horde's 10,000, dunes distances, sprite and
  UI scenes), so the environment block names no adapter or capability path.
- **Debug-panel rows** beyond Frame (P10): sorted passes, CPU breakdown,
  counters, memory, jobs, freeze. `DebugModule` labels share one namespace.
- The profiler has not benchmarked its own spans. `--cfg crcbl_trace_off` waits
  for a shipping build (never a Cargo feature); Tracy only on demonstrated need.
- A copy pass gets no timing row (`cull-stats-readback` in a forward frame), and
  a pass's timing no longer includes its barriers.
- **`--paced`** for a measured run that keeps its frame pacing: decided
  2026-09-06, unbuilt.
- **`CRCBL_TARGET`** set by a build script in `crcbl-cli`: decided 2026-08-30,
  unbuilt.
- No baseline for the job pool.
- `apps/bare` neither drains the trace nor calls `init_from_env`, so its trace
  is one buffer and then a `dropped` count. A malformed `CRCBL_TRACE` is silent,
  as `CRCBL_LOG` is. `ThreadTrack::new` is public with only test callers.
- **Counters:** the culling ring reads the camera's cull only; triangles are
  absent for indirect draws; and the ring's rule (submit the executed graph
  before the next `begin_frame`) cannot be enforced from inside.
- A browser build panics on the first span if the gate is set (`Instant::now`);
  [the clock is a call](dependency-calls.md).
