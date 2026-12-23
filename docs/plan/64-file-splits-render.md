# 64 — Files into modules: Render

**Status:** planned 2026-12-23, on the owner's request. Nothing is done. The
frame, the sizes and the checks every area shares are in
[62-file-splits.md](62-file-splits.md).

The area is `crcbl-render`, `crcbl-frame`, `crcbl-shaders` and the render test
suites. Most of it is moves. The risk is in the cuts of the functions that build
and record a frame, because a golden comparison allows a tolerance.

## What was read

- Read in full, with comments removed: the production code of
  `crates/crcbl-render/src/forward.rs` and
  `crates/crcbl-render/src/forward/view.rs`.
- Read by item list, with bodies only where a seam runs: `draw_gen.rs`,
  `grass.rs`, `graph.rs`, `ui_pass.rs`, the tests that read source files, and
  the conditionals of `mesh.slang`. Of `frame_prepare.rs`, the comments of its
  long function.
- Read by item list only: the other files in the table below, and the test
  suites (test and helper names). A slice reads its file whole first, and
  reports a seam that does not hold.
- Not looked at: files under 1,000 production lines, except where named here. A
  second responsibility in one of them is not ruled out.

## `mesh.slang`: leave it whole

The backlog asked whether each build of
`crates/crcbl-shaders/shaders/mesh.slang` can still be followed through its
conditionals. It can.

A build is one target define and one entry point. The file has four `#if`
blocks, none nested, and no `__target_switch`:

- `D3D12_REGISTER`, a register annotation that only the HLSL build emits;
- `DRAW_INDEX_PARAMETER` and `DRAW_INDEX`, the draw index only SPIR-V has;
- the body of `draw_source`, for the same reason;
- `CRCBL_MESH_SEMANTIC`, the semantic names of the MSL build.

No condition wraps an entry point or changes how a surface is shaded. So the
shader body exemption holds, and no split is planned. Ask again if a condition
nests, wraps a whole stage, or changes shading by target. The tests that read
the file with `include_str!` are then left as they are.

## The files

Sizes are production and test lines, from the frame's survey.

| File                                          | Sizes           | Verdict                                                                                |
| --------------------------------------------- | --------------- | -------------------------------------------------------------------------------------- |
| `crates/crcbl-render/src/forward.rs`          | 12,230 / 11,734 | tests out, then modules, then cuts                                                     |
| `crates/crcbl/tests/render_e2e.rs`            | 0 / 8,825       | by subject under `render_e2e/`                                                         |
| `crates/crcbl-shaders/src/mesh.rs`            | 2,909 / 4,537   | `frame_uniforms`, `instance`, `mesh_entry`, `material`, `shapes`                       |
| `crates/crcbl/tests/forward_e2e/shadow.rs`    | 0 / 4,367       | `harness`, `filter`, `cascades`, `atlas_view`, `spot`, `point`, `pair`, `casters`      |
| `crates/crcbl-render/src/forward/view.rs`     | 4,197 / 0       | `desc`, `pipelines`, `build`, `begin`, `passes`, `renderer`                            |
| `crates/crcbl/tests/forward_e2e/occlusion.rs` | 0 / 3,629       | `harness`, `reconstruction`, `knobs`, `bent_direction`                                 |
| `crates/crcbl-render/tests/graph_compile.rs`  | 0 / 3,051       | `imports`, `transients`, `barriers`, `validation`, `engine_passes`                     |
| `crates/crcbl-frame/src/graph.rs`             | 3,002 / 0       | `builder`, `compiled`, `error`, `tracking`, `compile`                                  |
| `crates/crcbl-render/src/draw_gen.rs`         | 2,531 / 276     | `pipelines`, `build`, `layout`, `record`; `compute.rs` and `layout_entry.rs` beside it |
| `crates/crcbl-shaders/src/atmosphere.rs`      | 2,197 / 2,170   | `bake`, `sky_view`, `aerial`, `march`                                                  |
| `crates/crcbl-frame/src/ui_pass.rs`           | 1,893 / 0       | `build`, `record`                                                                      |
| `crates/crcbl-render/src/grass.rs`            | 1,838 / 0       | `scene`, `pipelines`, `pass`                                                           |
| `crates/crcbl-render/src/shadow.rs`           | 1,606 / 1,566   | `filter`, `selection`                                                                  |
| `crates/crcbl-frame/src/texture.rs`           | 1,519 / 1,352   | `batch`, `cleared`                                                                     |
| `crates/crcbl-render/src/probe_capture.rs`    | 1,436 / 460     | leave: one operation, one capture                                                      |
| `crates/crcbl-render/src/sprite_pass.rs`      | 1,433 / 1,381   | tests out only: one pass and its shader's layouts                                      |
| `crates/crcbl-render/src/ssao.rs`             | 1,359 / 311     | `settings` (the console variables and what they select)                                |
| `crates/crcbl-render/src/mesh_pool.rs`        | 1,326 / 1,133   | `free_list` (the range allocator)                                                      |
| `crates/crcbl-render/src/skinning.rs`         | 1,262 / 1,592   | `cpu` (`blend`, `normal_basis`, `skin_vertex`)                                         |
| `crates/crcbl-shaders/src/cluster_dag.rs`     | 1,183 / 1,018   | `codec` (`to_bytes`, `from_bytes`, its errors and reader)                              |
| `crates/crcbl-shaders/src/probe.rs`           | 1,153 / 1,371   | `volume` (`ProbeVolume` and the irradiance lookups)                                    |
| `crates/crcbl-render/src/scene.rs`            | 1,094 / 346     | leave: the description and a demo scene of under 200 lines                             |
| `crates/crcbl-render/src/water.rs`            | 1,081 / 198     | `bodies` (`WaterBodies` and its per-frame buffers)                                     |
| `crates/crcbl-render/src/volumetric.rs`       | 1,072 / 0       | leave: one pass                                                                        |
| `crates/crcbl-shaders/src/meshlet.rs`         | 1,069 / 730     | leave: the format and demo clusters of under 200 lines                                 |
| `crates/crcbl-shaders/src/ltc.rs`             | 1,010 / 569     | `fit` (the fit; `ltc::bake` is already a function)                                     |

`crates/crcbl-shaders/tools/compile-shaders.sh`, `build.rs`, the `cook-*` tools
and the two `run-*-e2e.sh` scripts of these suites are under 1,000 lines. The
other shaders are exempt, as `mesh.slang` is.

## `forward.rs`

`ForwardRenderer` stays in `forward.rs`. Each child of `forward/` takes the
items of one subject and its own `impl` block. Beside the five modules that
exist, and `view`:

| Module under `forward/` | Holds                                                              | About |
| ----------------------- | ------------------------------------------------------------------ | ----- |
| `build`                 | the constructors, `build`, upload retirement                       | 2,500 |
| `load`                  | `check_scene`, geometry and material loading, `ResidentMesh`       | 600   |
| `bindings`              | the `*_BINDING` constants, `SharedBindings`, `MeshGroup`           | 700   |
| `pipelines`             | `MeshModules`, `SidedPipelines`, the fullscreen builders           | 900   |
| `shadow_pass`           | `add_shadow_pass`, punctual faces, tile helpers, shadow accessors  | 1,100 |
| `record`                | `add_passes` and its variants, `add_frame_passes`, the pass bounds | 1,100 |
| `instances`             | instances and skinned instances                                    | 600   |
| `probe_volume`          | probe capture and the clipmap following a point                    | 200   |
| `debug_view`            | `DebugView`, its setters and getters, wireframe                    | 700   |
| `environment`           | sky, atmosphere, fog, water, grass, wind, lights, ground grid      | 500   |
| `quality`               | exposure, curve, render scale, anisotropy, LOD, effect requests    | 500   |
| `culling`               | the occlusion, skinning and point-face culling setters and getters | 150   |
| `inspect`               | the buffers, counters and facts a caller or test reads back        | 400   |
| `release`               | `Rollback`, `destroy`                                              | 300   |

`present_target`, `spin`, `debug_draw` and the placeholder texels stay in
`forward.rs`. The page accessors and `PageKind::format` join `pages`.
`begin_frame` and `begin_skinned_frame` join `frame_prepare`. The sizes are by
item spans and are approximate.

Two sizes stay past the limit after the moves. `build` is one function, which
moves whole; the cuts below send its stages to `load`, `bindings`, `pipelines`
and `shadow_pass`, and leave `build` at about 1,000. `forward.rs` ends at about
1,700 lines, most of them the struct. Its `shadow_*` fields are one piece of
state with its methods: they become one struct in `shadow_pass`, which leaves
about 1,450.

**Tests.** `mod tests` moves whole to `forward/tests.rs`. It is past the test
limit there, so it is split beside the modules that directory already has:
`harness` (the openers, the console switches, the recorder helpers),
`geometry_paths`, `frame_blocks`, `scene_description`, `recording`,
`shadow_atlas`, `quality`, `effect_passes`, `materials`, `skinned` and
`atmosphere`.

## `forward/view.rs`

| Module under `forward/view/` | Holds                                                                   | About |
| ---------------------------- | ----------------------------------------------------------------------- | ----- |
| `desc`                       | `ViewId`, `ViewMask`, `ViewDesc` and the other public types             | 300   |
| `pipelines`                  | `ViewPipelines`, `ViewPipelineLayouts`, `ContentPasses`                 | 300   |
| `build`                      | `View::build`, `build_into`, `build_passes`, `build_content`, `destroy` | 700   |
| `begin`                      | `ViewFrame`, `View::begin_frame`                                        | 600   |
| `passes`                     | `add_cull`, `add_passes` and what they pass along                       | 1,400 |
| `renderer`                   | the `impl ForwardRenderer` for making and beginning views               | 400   |

`view.rs` keeps `View`, `ViewInputs` and `task_lanes`. Items that are
`pub(super)` today become `pub(in crate::forward)` where a child of `view` holds
them, and the public types are re-exported from `view`.

## The other files

- `graph.rs` keeps the ids, the imports and the nodes. `builder` is
  `RenderGraph` and `PassBuilder`; `compiled` is `CompiledGraph`, `PassContext`,
  execution and the dump; `error` is `GraphError` and the import conflicts;
  `tracking` is `Tracked`, `Subrect` and `ImageTracker`; `compile` is `compile`
  and the validation. `TransientBufferDesc::storage` moves to `transient.rs`,
  where the type is.
- `draw_gen.rs` keeps the public types, `DrawGen`, `begin_frame_with` and
  `Rollback`. `layout` holds the word and offset accessors. The free functions
  serve many passes, so they leave for `crcbl-render`, not for `draw_gen/`:
  `uniform` and `storage` to `layout_entry.rs`, `bound` and `compute_pipeline*`
  to `compute.rs`.
- `grass.rs` keeps the public types, `GrassFrame` and the two binding modules.
  `scene` is `GrassScene`, `Resident` and `Wind`; `pipelines` the layouts and
  pipeline sets; `pass` is `Grass` and `GenGroup`.
- `shadow.rs` keeps the cascades and the light matrices. `filter` is `Filter`
  and its console variables; `selection` is which lights get which tiles.
- `mesh.rs` keeps the module doc, the vertex and `DrawConstants`.
  `frame_uniforms` takes its offsets and view constants with it. Its tests go to
  `mesh/tests/` as `layouts`, `views`, `shader_copies`, `geometry` and
  `shadow_filter`.
- `atmosphere.rs` keeps the tables and `Atmosphere`. `bake` is everything below
  the `RUNTIME PATH ENDS` marker.
- **Test suites** keep their root file, so their binaries and the paths that
  docs and shaders cite stay. `render_e2e.rs` mounts `lights`, `local_shadows`,
  `area_light`, `materials`, `ambient_occlusion`, `reflections`, `bloom`,
  `antialiasing`, `probes`, `sky`, `parity` and `frames` with `#[path]`, as it
  mounts its other modules. `graph_compile.rs` does the same. The `forward_e2e`
  files take child modules in `shadow/` and `occlusion/`.

## Long functions

Over 100 lines of code, comments not counted. Cut at these steps:

| Function                              | Steps                                                                                                                                                                                                           |
| ------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `ForwardRenderer::build` (1,305)      | scene tables; bucket and level tables; cluster pool and selection buffers; mesh layout; draw-constants buffer; atlas and lookup textures; pipelines; primary view; draw-constants writes; shadow views; tonemap |
| `View::add_passes`                    | targets; depth prepass; occlusion and contact; colour; grass and sky; volumetric; reflections; water; bloom and exposure; tonemap; resolve                                                                      |
| `begin_frame_body` in `frame_prepare` | frozen settings; cascades; light rows; shadow selection; views                                                                                                                                                  |
| `UiRenderer::build`                   | page textures; layouts and pipelines; per-frame buffers                                                                                                                                                         |
| `add_shadow_pass`                     | what to draw; the atlas pass; the sun's RSM pass; the punctual RSM pass                                                                                                                                         |
| `View::begin_frame`                   | lighting and light grid; the uniform block; screen passes; content; post passes; cull                                                                                                                           |
| `View::build_into`                    | generator and lights; per-frame bind groups; screen passes; the value                                                                                                                                           |
| `add_frame_passes`                    | check the views; imports; shadow pass; counters; secondary views; primary view                                                                                                                                  |
| `DrawGen::build`                      | tables; per-frame buffers; bind groups                                                                                                                                                                          |
| `compile` in `graph.rs`               | validate; allocate transients; barriers per pass; final barriers and pool record                                                                                                                                |
| `check_scene`                         | page references; DAG levels; clusters; capacities                                                                                                                                                               |

The steps of `begin_frame_body`, `UiRenderer::build` and `DrawGen::build` are
from comments and item names, so the writer confirms them.

Also over 100 lines, and not read: `add_passes` in `grass`, `ssr`, `water`,
`bloom`, `cmaa2`, `volumetric`, `ssao` and `exposure`, `record_passes`,
`DrawGenPipelines::build`, `add_pass` in `ui_pass`, `stage_cleared_texture`,
`Resident::upload`, `OcclusionPyramid::prepare`, `upload_inputs`,
`parse_manifest` and `main` in `crates/crcbl-shaders/build.rs` (156). A pass
recorder is cut into one function per recorded pass.

Leave: `MeshGroup::entries`, and the functions that only declare a layout or
build one set of pipelines (the `new` of `ssr`, `bloom`, `cmaa2`, `volumetric`,
`grass`, `sky_pass` and `ssao`; the `build` of `sprite_pass`, `debug_draw`,
`exposure` and `skinning`; `build_raster` and `build_resolve`). They were judged
by their names; the slice that splits or cuts their file reads them, and reports
one that does more.

## Names

| Old                                                                            | New                          | Kind                     | Who sees it                                                                 |
| ------------------------------------------------------------------------------ | ---------------------------- | ------------------------ | --------------------------------------------------------------------------- |
| byte-size `*_SIZE` constants of the three crates, except `FRAME_UNIFORMS_SIZE` | `*_BYTES`                    | constants, mostly public | users of the published crates                                               |
| `PITCH_LIMIT` in `orbit` and `fly`                                             | `PITCH_MAX_RADIANS`          | constant, one public     | users of `crcbl::render::orbit`: `apps/puppet`, `breach`, `shard`, `towers` |
| `DRAW_CONSTANTS_BLOCK`                                                         | `DRAW_CONSTANTS_BLOCK_BYTES` | private constant         | nobody                                                                      |

The byte sizes, by name: `CONSTANTS_SIZE`, `CONSTANTS_UNIFORM_SIZE`,
`DRAW_CONSTANTS_SIZE`, `CLUSTER_DRAW_CONSTANTS_SIZE`, `CLUSTER_PARAMS_SIZE`,
`DRAW_ARGS_SIZE`, `MESH_ARGS_SIZE`, `SLOT_ARGS_SIZE`, `PARAMS_SIZE`,
`GEN_PARAMS_SIZE`, `GATHER_PARAMS_SIZE`, `PROBE_PARAMS_SIZE`,
`PROBE_VOLUME_SIZE`, `FIELD_BLOCK_SIZE`, `MEASURED_SIZE` and `grass::TILE_SIZE`.
The slice checks each one's use first. `DFG_SIZE`, `LTC_SIZE` and the
`*_WORKGROUP_SIZE` family are not bytes and keep their names. `*_STRIDE` keeps
its name: a stride is in bytes throughout.

- `DRAW_ARGS_SIZE` is two constants. `draw_gen`'s is the indexed structure, so
  it becomes `DRAW_INDEXED_ARGS_BYTES`; `grass`'s becomes `DRAW_ARGS_BYTES`.
  Both then match the HAL's names for those sizes.
- `FRAME_UNIFORMS_SIZE` is left out. Comments in `mesh.slang` and `grass.slang`
  name it, and a comment edit changes their source hashes. The next change that
  edits both shaders renames it, and the backlog holds that.
- `crcbl-vk`, `crcbl-mtl`, `crcbl-dx12` and `apps/quarry` use or mirror these
  names. See "Order against other work".

A user changes the path or name in their code; an old name is a compile error.
Names that a `.slang` file spells stay as the shader has them, so a Rust test
that matches the two by name is updated, not the shader. No config key,
environment variable, CLI flag or console variable changes.

## Rust idiom

- **`#[allow]` with no `reason`,** 6, found by
  `git grep '\[allow(' crates/crcbl-render/src crates/crcbl-shaders/src` (and
  none in `crcbl-frame`). Five silence pedantic cast lints, which the workspace
  does not enable, so an `#[expect]` would fail under `-D warnings`: delete
  them. `add_gather` in `ssao.rs` gets
  `#[expect(clippy::too_many_arguments, reason = "…")]`.
- **Helpers written more than once,** and their signatures differ:
  - The bind group layout entry constructors, three times. `draw_gen`'s are for
    compute only; `grass`'s and `water`'s take a visibility. One home,
    `layout_entry.rs` in `crcbl-render`: R11 makes it from `draw_gen`'s, and R39
    adds the visibility and folds in the others.
  - `entry` or `entry_point`, the stage lookup with its error, in `forward`,
    `sprite_pass`, `debug_draw`, `grid`, `probe_capture` and `ui_pass`; `grown`
    in `sprite_pass`, `debug_draw` and `ui_pass`; `padded_row_pitch` and
    `color_range` in `texture` and `probe_capture`. These cross the crate line,
    so their home is `crcbl-frame`, as public items: it widens that crate's API.
    `entry` takes the shader, `grown` the floor, which differs between files.
- **Hand-written cleanup ledgers:** `struct Rollback` in 8 files of
  `crcbl-render` and 1 of `crcbl-frame` (`git grep -c 'struct Rollback\b'`).
  `partial::Partial` in `crcbl-render` exists for the same thing, but holds only
  `Copy` handles. Seven ledgers fit it; `forward.rs`'s holds pools, textures and
  passes and stays.
- **Eight `bool`s resolved by precedence:** `debug_view`. See decision 1.
- No `.unwrap()` in production lines, no `get_` function and no `mod.rs` under
  `src/` was found in the three crates.

## Slices, in build order

Tests move first, then test suites split, then modules move, then cuts, renames
and idiom. Each move slice is one source file, one commit per new module, made
by a script driven by item names that stops at an item it does not know.

**Tests out.** An inline `mod tests` of more than 1,000 lines, in a file this
plan touches, moves to `<module>/tests.rs`. A path in `include_str!` gains one
`../`. The `cfg` attribute moves to the `mod` line. Where the same file is split
under "Modules" below, this is the first commit of that slice.

- **R1:** `sprite_pass.rs`, which needs nothing else.
- **R2:** `forward.rs`.
- **R3:** split `forward/tests.rs` by the modules above.

**Test suites.**

- **R4:** `render_e2e.rs`.
- **R5:** `forward_e2e/shadow.rs`.
- **R6:** `forward_e2e/occlusion.rs`. Two tests stay in `occlusion.rs`, because
  `ssao.slang` names them by path: `the_tangential_occlusion_line_does_not_step`
  and `the_bent_direction_leans_out_of_the_occluded_band`.
- **R7:** `graph_compile.rs`.

Comments outside the shaders cite tests by module path, such as
`forward_e2e::occlusion::…` in `crates/crcbl-shaders/src/ssao.rs`. No check
reports a stale one, so R5 and R6 grep for every name they move. One of those
comments already names a test that does not exist
(`…_leans_out_of_the_occluded_corner`).

**Modules.** Public items are re-exported from the old path, which the `cook-*`
tools use.

- **R8:** `forward.rs` into the modules above.
- **R9:** `forward/view.rs`.
- **R10:** `graph.rs`.
- **R11:** `draw_gen.rs`. First `layout_entry.rs` for `uniform` and `storage`,
  and `compute.rs` for `bound` and `compute_pipeline*`.
- **R12:** `atmosphere.rs`, in this order:
  - the tests move out;
  - the transcendental test reads a list of files, and a test fails when a file
    under `atmosphere/` other than `bake.rs` and the tests is missing from it.
    Proof: a banned call planted in a listed file turns it red, and so does an
    unlisted file;
  - `bake`, then `sky_view`, `aerial` and `march`, each added to the list in its
    own commit.
- **R13:** `mesh.rs`: the tests move out and split as above, then the modules.
- **R14:** `grass.rs`. The pass-count test then reads `grass/pass.rs`.
- **R15 to R24,** one file each, in this order: `ui_pass.rs`, `shadow.rs`,
  `texture.rs`, `ssao.rs`, `mesh_pool.rs`, `skinning.rs`, `cluster_dag.rs`,
  `probe.rs`, `water.rs`, `ltc.rs`. The tests of `shadow.rs`, `texture.rs`,
  `mesh_pool.rs`, `skinning.rs`, `cluster_dag.rs` and `probe.rs` move out first.

**A fix, then cuts.** One cut per commit, each proven by putting the pieces
back.

- **R25:** `build` takes `probe_gather` out of its rollback on the next line, so
  a later failure leaks it. Fix it, with a test that fails a later step.
- **R26:** `ForwardRenderer::build`, one step per commit. Then each new function
  moves to the module named above, a commit each.
- **R27:** the shadow state of `ForwardRenderer` into one struct.
- **R28:** `add_shadow_pass`.
- **R29:** `add_frame_passes`.
- **R30:** `begin_frame_body`.
- **R31:** `check_scene`.
- **R32:** `View::add_passes`.
- **R33:** `View::begin_frame`.
- **R34:** `View::build_into`.
- **R35:** `compile`, `DrawGen::build`, `UiRenderer::build`.
- **R36:** the unread functions: read each, cut the ones with separate steps,
  one file per slice. The files are `grass`, `ssr`, `water`, `bloom`, `cmaa2`,
  `volumetric`, `ssao`, `exposure`, `draw_gen`, `ui_pass`, `texture`,
  `occlusion_cull`, `probe_capture`, `manifest.rs` and `build.rs`. `grass` and
  `water` change their pass-count tests in the same commit.

**Renames and idiom.**

- **R37:** the byte-size constants. `Breaking` in the changelog.
- **R38:** `PITCH_LIMIT`, `DRAW_CONSTANTS_BLOCK` and the `allow`s, a commit
  each.
- **R39:** one home for each repeated helper, a commit each. For the layout
  entry constructors, `layout_entry.rs` gains the visibility argument and the
  copies in `grass` and `water` fold into it.
- **R40:** seven `Rollback` ledgers onto `Partial`, a file per commit.

## Pixels and hashes

**No slice edits a `.slang` file, a committed artifact, a cooked table or a
golden image.** So no artifact hash changes. Each slice proves it with an empty
`git diff --stat` over the `shaders`, `spirv`, `wgsl`, `msl`, `dxil`, `clusters`
and `tables` directories of `crcbl-shaders` and over the golden directories.
`the_recorded_source_hash_matches_the_source_on_disk` and
`compile-shaders.sh --check` in the `shaders` job confirm it.

- **The trap is a comment.** A `.slang` comment is part of the hashed source.
  `ssao.slang` names two tests by module path and `atlas_view.slang` names
  `forward_e2e/shadow.rs`; R5 and R6 are shaped so those stay true.
- **Moves cannot change a pixel** if the line comparison holds.
- **Cooked bytes:** R12, R21 and R24 move bake and codec code. The `cook-*`
  examples run with `--check` for atmosphere, LTC and the clusters.
- **R26 to R36, R39 and R40 could change a pixel**: a pass, a binding, a barrier
  or a uniform write out of order. Two proofs, neither committed.

**The null backend.** For a fixed scene on each geometry path with every effect
on, dump after the frame and before teardown, since the recorder's lookups
answer for live objects only. Dump the recorded commands, the compiled graph,
`buffer_bytes`, `bind_group_entries`, `bind_group_layouts_created` and
`pipelines_created`, before and after. They are identical, and the dump is first
shown to differ for a planted change. It is weaker than the GPU: a write event
has only a length, `buffer_bytes` holds mappable buffers only, a creation event
has only a kind and a label, and no raster, depth, blend or sampler state is
recorded. For those descriptors the proof is putting the pieces back, and the
bytes below.

**GPU bytes,** on one machine and one Vulkan driver:

- Run the golden suites with `CRCBL_BLESS=1` and `--no-fail-fast`. A blessed
  image is an error and nextest stops at the first, so without the flag most
  PNGs are not rewritten and compare equal. The run fails by design; judge it by
  the files, and require every expected PNG to have been rewritten.
- Leave out `the_three_paths_committed_goldens_agree_at_both_dolly_stops`, which
  under `CRCBL_BLESS` writes one committed golden over another.
- Run the base twice and compare those first: a PNG that differs between two
  base runs proves nothing. Then run the change, compare byte for byte, and
  discard the images.
- The suites are `run-render-e2e.sh`, `run-mesh-e2e.sh`, `run-sprite-e2e.sh`,
  `run-gltf-e2e.sh`, `apps/quarry/tests/run-quarry-e2e.sh` and each app's
  `run-*-golden.sh`. `forward_e2e` has no goldens; it still has to pass.
- `render_e2e` goldens draw only the path the device picks. Quarry's cover the
  three paths.

Bytes are proven on that one driver. Metal, D3D12 and WebGPU are held only
within CI's tolerance, which `Tolerance::RASTERISER` sets.

## What breaks silently

- **The atmosphere guard.** It reads `atmosphere.rs` between two markers. Code
  moved out of the file is no longer checked, and the test stays green. R12
  changes that test before it moves any code.
- **Tests that read their own source:** `grass/tests.rs` reads `grass.rs` for
  `add_passes`, and `water.rs` and `sky_pass.rs` read themselves. A moved body
  turns them red; keep the include on the file that holds it.
- **The pass-count tests** in `grass/tests.rs` and `water.rs` count calls in the
  text of `add_passes`. After a cut they must read the new functions, the check
  for no `encoder.draw(` too, which otherwise passes over nothing.
- **A forgotten `mod`** drops tests from a suite and the run stays green.
  Compare `cargo nextest list` before and after, with `--run-ignored all` and
  each suite's feature.
- **Intra-doc links** such as `[SHADOW_LOD_BIAS]` stop resolving when items
  part. The `cargo doc` gate finds them, private items included.
- **"Above" and "below" in comments**, which `forward.rs` uses often.
- `docs/notes/` cites several of these files. The paths stay valid; a sentence
  about where a symbol lives goes stale, so each slice greps its symbols.
- Log targets follow the module. A filter on `crcbl_render::forward` still
  matches its children.

## Checks

The frame's, with `-p crcbl-render`, `-p crcbl-frame` or `-p crcbl-shaders`, and
the suites' features for R4 to R7. `crcbl-render`'s tests are behind
`not(target_arch = "wasm32")`, so also lint for `wasm32` as that job does. The
golden suites run on lavapipe, WARP and Metal only in CI, so a pull request or a
dispatched run gives that verdict before a cut lands.

## Order against other work

Plan 63 shares no file. No open branch names one of these files. Plans 29, 33,
53, 55, 57, 58 and 59 add to `ForwardRenderer`, `mesh.slang`, `draw_gen.rs`,
`mesh.rs` or `scene.rs`, so R1 to R24 go before their next rung, or a rung lands
first and the move scripts run after it.

R37 also edits files of the Native GPU and Apps areas (66 and 69). It lands
before or after their moves of those files, never beside them; those two plans
say which.

## Left alone, and decisions for the owner

- **`mesh.slang` and the other shaders**, as above.
- **`probe_capture.rs`, `volumetric.rs`** and the production half of
  `sprite_pass.rs`: one responsibility each.
- **`scene.rs` and `meshlet.rs`:** just past 1,000 lines, and their demo content
  is too small to be worth a module.
- **Inline tests under 1,000 lines** stay inline.

For the owner:

1. **Make the debug views one enum?** `debug_view` answers from eight `bool`s in
   a fixed order, so two can be on at once, and turning one off brings the other
   back. An enum drops that. Recommended: leave.
2. **Rename the byte sizes (R37)?** It touches public names in published crates
   for a unit in the name. Recommended: yes, before 1.0, in one change.
3. **Put the ledgers onto `Partial` (R40)?** It changes failure paths, which the
   goldens do not see. Recommended: yes, one file at a time, each with its leak
   test.
4. **Make `set_skinned_instance` return a `Result`?** It panics on a box that
   `add_skinned_instance` returns an error for. The panic is documented and
   tested. Recommended: leave; a box that changes each frame goes through
   `set_skinned_bounds`, which returns the refusal.
