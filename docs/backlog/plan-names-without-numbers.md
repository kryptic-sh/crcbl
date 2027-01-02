# Code comments still cite plans by number

2027-01-02

Plan files, the plan lists and everything under `docs/` now name plans, and so
do the comments in `apps/`, `web/`, `tools/`, `.github/`, the root `Cargo.toml`
and the library crates, `crcbl-hal`, `crcbl-vk` and `crcbl-dx12` included.
`crcbl-mtl` and the shader sources still use the old numbers, so
`docs/backends.md` and `rendering.md` keep their "Code comments still cite the
plan as" tables. Drop each table with the last citation it resolves.
`docs/tooling.md` keeps one too, for the UI plan, whose rungs `crcbl-ui` and
`crcbl-reflect` still cite.

The number in a citation resolves through the old lists, which name every plan
and sample, finished ones included:
`git show d3d12e27:docs/plan/README.md d3d12e27:docs/plan/sample/README.md`. A
plan's number and a sample's are separate series.

To do, the code comments first, then the shaders:

- Reword the comments in `crcbl-mtl`. They need the full gate. Some quote a
  record heading (_What the deleted … plan left behind_) that no longer carries
  the number.
- Reword the shader sources under `crates/crcbl-shaders/shaders/`. Their hashes
  are pinned, so this needs the pinned compilers and an artifact rebuild; do it
  with the edits [stale source comments](stale-source-comments.md) lists. The
  plan paths they name (`grass.slang`, `grass_gen.slang`, `water.slang`,
  `water_copy.slang`, `wind.slang`) are excused in `allowed()` of
  `tools/check-doc-citations.sh`; delete those entries with the edit.

The searches, with their counts on 2027-01-02. They over-count, since "stage N"
also names pipeline stages, and miss a mention wrapped over two lines or written
as "breakout (01)". `$P` is `\b(plan|topic|stage|sample)s?[ -]+[0-9]{1,2}\b` and
`$S` is
`\b(0[1-9]|[1-6][0-9]|7[01])-(foundations|vulkan-backend|gpu-driven|ecs-server|physics|assets-scenes|ui-debug|editor|backends-metal|wasm-webgpu|cli-headless|testing|audio|persistence|windowing|animation|render-|input|netcode|lod|contact-solver|capabilities|profiling|webgpu-stream|steam|lighting|shadows|ambient|reflections|post-processing|antialiasing|irradiance|volumetrics|debug-console|file-splits)`.

- Outside `docs/` and the shaders,
  `git grep -niE "$P" -- . ':!docs' ':!CHANGELOG.md' ':!AGENTS.md' ':!tools/check-doc-citations.sh' ':!crates/crcbl-shaders/shaders'`
  gives 9 lines, and `$S` with the same paths 3. Either matches in 8 files.
- Lines matching either, by crate: `crcbl-mtl` 6, `crcbl-shaders` 3,
  `crcbl-audio` 2 and `crcbl-image` 1. Nothing outside `crates/` matches. What
  matches in `crcbl-shaders`, `crcbl-audio` and `crcbl-image` is arithmetic such
  as `sample - 0.5`.
- Shaders, `git grep -niE "$P" -- crates/crcbl-shaders/shaders` gives 116 lines
  and `$S` gives 1; either matches in 24 files.

A plan's section is also cited with `§` and no plan number, which `$P` and `$S`
miss. This search leaves out most external specifications:

```sh
git grep -nI '§ \?[0-9]' -- . ':!docs' ':!CHANGELOG.md' ':!AGENTS.md' \
  ':!crates/crcbl-image/src/gif.rs' ':!crates/crcbl-scene/src/simplify.rs' \
  ':!web/tools/probe-groups/sampling.mjs' |
  grep -viE 'RFC|glTF|Ericson|Collision|Detection|Astrodynamics|CFR|IEEE|FIPS|Noise|draft-|CSS|Selectors|Majercik|Hillaire|pix\.md|§[0-9]+\.[0-9]+\.[0-9]'
```

On 2027-01-02 it gives 86 lines, none outside `crates/`. Plan sections are the
shader sources' 60 lines in 11 files (and two more in `mesh.slang` that the
filter drops, "§2's third texture page" and "§2's pricing paragraph"). The rest
cite an external specification or paper whose name is on another line, and stay:
`crcbl-sprite` 13 lines in 3 files, `crcbl-webgpu` 3 in 2, `crcbl-net` 2 in 2,
the `.rs` files of `crcbl-shaders` 2 in 1, and one each in `crcbl-ecs`,
`crcbl-font`, `crcbl-phys`, `crcbl-ragdoll`, `crcbl-scene` and `crcbl-ui`.

Wrapped mentions, which the line searches miss, are found per file with
`git ls-files -z -- . ':!docs' ':!CHANGELOG.md' ':!AGENTS.md' | xargs -0 grep -IPzl '(?i)\b(plan|topic|stage|sample)s?(\x27s)?[ \t]*\n[ \t]*(//[/!]?|\*|#)?[ \t]*[0-9]{1,2}\b'`.
On 2027-01-02 it named `triangle.slang`.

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

`crcbl-hal`, `crcbl-vk` and `crcbl-dx12` keep theirs only in strings a program
or a test prints, which need a change of their own: "P1" in assertion messages
of `crcbl-hal`'s `pipeline.rs` and `crcbl-vk`'s `debug.rs`, "P14" in the AppKit
refusal of `crcbl-vk`'s `surface.rs`, and "slice" for a delivery slice in
`crcbl-hal`'s `capability/parity.rs` (a divergence reason) and `crcbl-dx12`'s
`device/readback.rs`, `device/tests/refusals.rs` and `instance.rs` tests.

The other library crates keep slice ids in files that cited no plan number,
mostly `crcbl-shell`'s backends and tests, and in `crcbl-cli`, `crcbl-steam` and
`crcbl-store`. In the files already reworded, the puppet sample plan's open
milestone, `P5` as test data in `crcbl-cli` and "slice 0", a froxel slice, still
match. `crcbl-shaders` has an assertion message naming "the priority rung"
(`mesh/tests/layouts.rs`).

Outside `crates/`, the same is true of files that cited no plan number: sample
files such as `apps/alcove/src/lib.rs`, `apps/viewer/src/lib.rs`,
`apps/tumble/src/lib.rs`, `apps/sandbox/src/args.rs` and
`apps/quarry/Cargo.toml`, several `web/run-*.sh` scripts,
`web/tools/browser-e2e.mjs`, `.github/workflows/cron.yml` and `.gitattributes`.
The open sample plans' milestones (tide, shard, breach, sparks, puppet, hud,
orbit) are not finished ones and may stay with the plan's name. Text players or
visitors see keeps its ids until a change of its own: `apps/shard/src/gpu.rs`'s
"raster only (milestone 1)" and the phase badges in `web/pages/`.

- `git grep -nE "$I"` with the same paths as above gives 494 lines, and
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
