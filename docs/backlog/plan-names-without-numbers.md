# Code comments still cite plans by number

2026-12-26

Plan files, the plan lists and everything under `docs/` now name plans. Code
comments, and the files outside `docs/` listed below, still use the old numbers,
so `docs/backends.md`, `rendering.md`, `simulation.md`, `tooling.md` and
`browser.md` keep their "Code comments still cite the plan as" tables. Drop each
table with the last citation it resolves.

The number in a citation resolves through the old lists, which name every plan
and sample, finished ones included:
`git show d3d12e27:docs/plan/README.md d3d12e27:docs/plan/sample/README.md`. A
plan's number and a sample's are separate series.

To do, the code comments first, then the shaders:

- Reword the comments by crate. They need the full gate. Some quote a record
  heading (_What the deleted … plan left behind_) that no longer carries the
  number, and `web/README.md` does too.
- `apps/towers/src/lib.rs` also quotes the renamed `docs/samples.md` heading
  "towers (07): the …".
- Reword the shader sources under `crates/crcbl-shaders/shaders/`. Their hashes
  are pinned, so this needs the pinned compilers and an artifact rebuild; do it
  with the edits [stale source comments](stale-source-comments.md) lists. The
  plan paths they name (`grass.slang`, `grass_gen.slang`, `water.slang`,
  `water_copy.slang`, `wind.slang`) are excused in `allowed()` of
  `tools/check-doc-citations.sh`; delete those entries with the edit.

The searches, with their counts on 2026-12-26. They over-count, since "stage N"
also names pipeline stages, and miss a mention wrapped over two lines or written
as "breakout (01)". `$P` is `\b(plan|topic|stage|sample)s?[ -]+[0-9]{1,2}\b` and
`$S` is
`\b(0[1-9]|[1-6][0-9]|7[01])-(foundations|vulkan-backend|gpu-driven|ecs-server|physics|assets-scenes|ui-debug|editor|backends-metal|wasm-webgpu|cli-headless|testing|audio|persistence|windowing|animation|render-|input|netcode|lod|contact-solver|capabilities|profiling|webgpu-stream|steam|lighting|shadows|ambient|reflections|post-processing|antialiasing|irradiance|volumetrics|debug-console|file-splits)`.

- Outside `docs/` and the shaders,
  `git grep -niE "$P" -- . ':!docs' ':!CHANGELOG.md' ':!AGENTS.md' ':!tools/check-doc-citations.sh' ':!crates/crcbl-shaders/shaders'`
  gives 837 lines, and `$S` with the same paths 43. Either matches in 366 files.
- Lines matching either, by crate: `crcbl-render` 277, `crcbl` 132,
  `crcbl-shaders` (its Rust) 102, `crcbl-hal` 53, `crcbl-vk` 44, `crcbl-scene`
  43, `crcbl-cli` 30, `apps/lantern` 25, `apps/sundial` 23, `crcbl-frame` 22,
  `crcbl-core` 12, `apps/quarry` 12, `apps/shard` 10, and under ten each in the
  rest of `crates/`, `apps/`, `web/`, `tools/`, `.github/` and `Cargo.toml`.
- Shaders, `git grep -niE "$P" -- crates/crcbl-shaders/shaders` gives 116 lines
  and `$S` gives 1; either matches in 24 files.

Wrapped mentions, which the line searches miss, are found per file with
`git ls-files -z -- . ':!docs' ':!CHANGELOG.md' ':!AGENTS.md' | xargs -0 grep -IPzl '(?i)\b(plan|topic|stage|sample)s?(\x27s)?[ \t]*\n[ \t]*(//[/!]?|\*|#)?[ \t]*[0-9]{1,2}\b'`.
On 2026-12-26 it named `crcbl-hal/src/device.rs`, `crcbl-render/src/shadow.rs`,
`crcbl-render/tests/graph_compile.rs`, `triangle.slang`,
`crcbl/src/screenshot/tests.rs` and `crcbl/tests/gpu_scene/cull_readback.rs`.
