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
  gives 207 lines, and `$S` with the same paths 25. Either matches in 114 files.
- Lines matching either, by crate: `crcbl-hal` 53, `crcbl-vk` 44, `apps/lantern`
  25, `apps/sundial` 23, `apps/quarry` 12, `apps/shard` 10, and under ten each
  in the rest of `apps/`, `web/`, `tools/`, `.github/`, `Cargo.toml`,
  `crcbl-mtl` and `crcbl-dx12`. The other library crates have no plan number
  left: what still matches in them is arithmetic such as `sample - 0.5`.
- Shaders, `git grep -niE "$P" -- crates/crcbl-shaders/shaders` gives 116 lines
  and `$S` gives 1; either matches in 24 files.

Wrapped mentions, which the line searches miss, are found per file with
`git ls-files -z -- . ':!docs' ':!CHANGELOG.md' ':!AGENTS.md' | xargs -0 grep -IPzl '(?i)\b(plan|topic|stage|sample)s?(\x27s)?[ \t]*\n[ \t]*(//[/!]?|\*|#)?[ \t]*[0-9]{1,2}\b'`.
On 2026-12-26 it named `crcbl-hal/src/device.rs` and `triangle.slang`.

Slice ids go with the numbers, from every file a change touches: P-numbers,
lettered rows, milestones and slice numbers. `crates/crcbl-render` has "slice N"
left in `layers.rs` and `sprite_pass/tests.rs`, and "the trap the plan names" in
`cull/occlusion/tests.rs` names no plan in its file. It also has
`ray_tracing_note()`'s "raster only (P7C)", a string players see on sample
panels, which needs a change of its own, and sample-plan milestones in comments,
among them `effect_passes.rs`.

`crates/crcbl/tests` has "the rung" of a finished plan in assertion and skip
messages (`mesh_e2e`'s `area_light.rs`, `debug_draw.rs` and `depth_only.rs`,
`forward_e2e/occlusion.rs`), and "slice" for a delivery slice in comments of
`forward_e2e/shadow/pair.rs`, `forward_e2e/shadow/harness.rs` and
`sprite_e2e/sprite/drawing.rs`.

`$I` is
`\bP[0-9]+(\.[0-9]+)?[A-C]?\b|\b[Rr]ows? \([a-g]\)|\b[Mm]ilestones?\b|\brung [0-9] adds\b|\b[Ss]lices? [0-9]`.
It over-counts too: a milestone or a `P` and a number can mean something else.

The other library crates keep slice ids in files that cited no plan number,
mostly `crcbl-shell`'s backends and tests, and in `crcbl-cli`, `crcbl-steam` and
`crcbl-store`. In the files already reworded, the puppet sample plan's open
milestone, `P5` as test data in `crcbl-cli` and "slice 0", a froxel slice, still
match. `crcbl-shaders` has an assertion message naming "the priority rung"
(`mesh/tests/layouts.rs`).

- `git grep -nE "$I"` with the same paths as above gives 702 lines, and
  `git grep -nE "$I" -- crates/crcbl-shaders/shaders` gives 14.

Rules for the crates still to do:

- Quotation marks stay only on words that are verbatim in a document that
  exists, and the comment names it. Otherwise paraphrase without marks; where no
  record holds the claim, state it as the code's own or drop it.
- Name a finished plan only for something its record still holds, with the topic
  doc at its first mention in each file.
- Say what a slice id stood for only where the sentence needs it. Look it up.
- After removing a citation, reread the file for "that plan", "the same plan"
  and "the plan" left pointing at nothing.
- Check the claim against the code before rewriting its citation.
- A `convar!` or `concommand!` doc comment is text the console prints, so a
  change to one changes what a player reads.
