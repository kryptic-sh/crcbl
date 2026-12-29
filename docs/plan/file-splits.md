# Files into modules

**Status:** planned 2026-12-23, on the owner's request. In progress: the WebGPU,
render, engine and native GPU splits are done. The rules are in `AGENTS.md`:
"File size", "Finding a seam", "Splitting is a move", "Naming" and "Rust".

The work is too large for one writer, so it is planned area by area. This file
is the frame: what is measured, how the areas are ordered, and what holds for
all of them. Each area has its own file.

| Area       | Holds                                                           | Plan                                           |
| ---------- | --------------------------------------------------------------- | ---------------------------------------------- |
| WebGPU     | `crcbl-webgpu`, its JavaScript half and that half's Node checks | done                                           |
| Render     | `crcbl-render`, `-frame`, `-shaders`, the render test suites    | done                                           |
| Engine     | `crcbl`, `crcbl-app`, `-cli`, `-server`, `-client`              | done                                           |
| Native GPU | `crcbl-hal`, `-vk`, `-mtl`, `-dx12`, `-dcomp`, the seam suite   | done                                           |
| Shell      | `crcbl-shell`, `-x11`, `-wayland` and their probes and scanner  | [shell splits](file-splits-shell.md)           |
| Libraries  | the other crates: ui, scene, phys, input, image, sprite, and on | [library splits](file-splits-libraries.md)     |
| Apps       | `apps/`                                                         | [apps splits](file-splits-apps.md)             |
| Web and CI | the rest of `web/`, `.github/`, the rest of `tools/`            | [web and CI splits](file-splits-web-and-ci.md) |

Libraries is not one thing to understand: each crate there is its own part, read
and planned on its own, in the one file.

## What an area file holds

1. **What was read**, and what was only outlined or skimmed.
2. **A verdict for each file** of the area in the survey, and for any smaller
   file with a second responsibility: the new modules by name, or why it is
   left.
3. **Long functions:** every function over 100 lines of code, comments not
   counted, is either cut at named steps or left with the reason.
4. **Names** that break the naming rules: old, new, kind, who sees it, and what
   a user changes.
5. **Rust idiom** findings, by file and symbol.
6. **Slices in build order**, each small enough for one coder and one review,
   one source file per move slice: what each does, how it is proven, what it
   must not break. Moves first, then cuts, then renames, then idiom, unless one
   needs another first.
7. **What breaks silently** there, and the checks beyond this file's.
8. **The order** against other plans and open branches.
9. **What is left alone**, and the decisions for the owner.

## Survey

Measured on 2026-12-23 at `4636a2e4`, over tracked files. For Rust, an inline
`#[cfg(test)]` module and every file that is only compiled for tests count as
tests; the tree holds 653,099 production and 622,867 test lines of Rust. For
JavaScript, the Node and browser checks under `web/tools/` count as tests.
Shader bodies are exempt from the limits, and generated shader artifacts are
left out.

The table lists every file past a limit (over 1,500 production or 3,000 test
lines) and every other file over 1,000 production lines: 85 past a limit, 78 of
them Rust, and 72 more to check for a second responsibility. A file of the
second kind is split only if it has one. Test scripts and test files under 3,000
lines are not listed.

| Area       | Past a limit | Production |  Tests | 1,000 to 1,500 | Their lines |
| ---------- | -----------: | ---------: | -----: | -------------: | ----------: |
| WebGPU     |           13 |     39,307 | 32,022 |              2 |       2,226 |
| Render     |           14 |     33,922 | 41,507 |             12 |      14,478 |
| Engine     |            8 |     25,128 | 17,507 |              4 |       5,026 |
| Native GPU |           13 |     31,743 | 32,938 |             11 |      13,277 |
| Shell      |           15 |     23,533 | 25,404 |             11 |      13,255 |
| Libraries  |            9 |     17,780 |  7,445 |             19 |      22,392 |
| Apps       |           11 |     19,587 | 19,263 |             12 |      15,380 |
| Web and CI |            2 |      4,489 | 11,995 |              1 |       1,396 |

The line columns count the files past a limit, not the whole area.

The row for `puppet`'s `map.rs` was counted again on 2026-12-26, after the
import reformat (one item per line) took it past 1,500 production lines. The
`probe_capture.rs` and `screenshot.rs` rows were measured after their splits.
Every other figure here and in the area files predates that reformat.

The verdicts come from the area files, which read the code; their seams, long
functions and names are there.

| File                                               | Production |  Tests | Area       | Verdict                               |
| -------------------------------------------------- | ---------: | -----: | ---------- | ------------------------------------- |
| `crates/crcbl-webgpu/src/probe.rs`                 |     15,922 |  8,034 | WebGPU     | split by probe: `probe/` (W4-W6)      |
| `web/tools/gpu-replay.mjs`                         |          0 | 10,909 | WebGPU     | stubs, then by section (W17)          |
| `web/engine/gpu-replay.js`                         |      8,212 |      0 | WebGPU     | tables, then the class (W15, W19-W21) |
| `web/tools/probe-groups.mjs`                       |          0 |  5,319 | WebGPU     | one module per probe (W22)            |
| `crates/crcbl-webgpu/src/hal/tests.rs`             |          0 |  3,505 | WebGPU     | split by area (W11)                   |
| `crates/crcbl-webgpu/tests/stream/`                |          0 |  3,442 | WebGPU     | split by area (W12)                   |
| `web/engine/gpu-probe.js`                          |      3,050 |      0 | WebGPU     | by probe (W14)                        |
| `web/engine/gpu-stream.js`                         |      2,671 |      0 | WebGPU     | `tables`, `reader`, `decode` (W16)    |
| `crates/crcbl-webgpu/src/tag.rs`                   |      2,129 |    788 | WebGPU     | leave: lookup tables                  |
| `crates/crcbl-webgpu/src/hal/device.rs`            |      2,060 |      0 | WebGPU     | `pending`, `tracking`, `checks` (W7)  |
| `crates/crcbl-webgpu/src/writer.rs`                |      1,979 |      0 | WebGPU     | by command family (W8)                |
| `crates/crcbl-webgpu/src/reader.rs`                |      1,669 |     25 | WebGPU     | `reader/fields` (W9), cut after       |
| `crates/crcbl-webgpu/src/command.rs`               |      1,615 |      0 | WebGPU     | leave: one enum                       |
| `crates/crcbl-webgpu/src/reply.rs`                 |      1,152 |      0 | WebGPU     | `reply/writer`, `reply/reader` (W10)  |
| `web/engine/gpu-reply.js`                          |      1,074 |      0 | WebGPU     | leave: one encoder                    |
| `crates/crcbl-render/src/forward.rs`               |     12,230 | 11,734 | Render     | tests out, then modules (R2, R8)      |
| `crates/crcbl/tests/render_e2e.rs`                 |          0 |  8,825 | Render     | by subject (R4)                       |
| `crates/crcbl-shaders/src/mesh.rs`                 |      2,909 |  4,537 | Render     | by type (R13)                         |
| `crates/crcbl/tests/forward_e2e/shadow.rs`         |          0 |  4,367 | Render     | by map kind (R5)                      |
| `crates/crcbl-render/src/forward/view.rs`          |      4,197 |      0 | Render     | by phase of a view (R9)               |
| `crates/crcbl/tests/forward_e2e/occlusion.rs`      |          0 |  3,629 | Render     | by subject (R6)                       |
| `crates/crcbl-render/tests/graph_compile.rs`       |          0 |  3,051 | Render     | by subject (R7)                       |
| `crates/crcbl-frame/src/graph.rs`                  |      3,002 |      0 | Render     | by stage of a graph (R10)             |
| `crates/crcbl-render/src/draw_gen.rs`              |      2,531 |    276 | Render     | four modules, helpers out (R11)       |
| `crates/crcbl-shaders/src/atmosphere.rs`           |      2,197 |  2,170 | Render     | by table and march (R12)              |
| `crates/crcbl-frame/src/ui_pass.rs`                |      1,893 |      0 | Render     | `build`, `record` (R15)               |
| `crates/crcbl-render/src/grass.rs`                 |      1,838 |      0 | Render     | `scene`, `pipelines`, `pass` (R14)    |
| `crates/crcbl-render/src/shadow.rs`                |      1,606 |  1,566 | Render     | `filter`, `selection` (R16)           |
| `crates/crcbl-frame/src/texture.rs`                |      1,519 |  1,352 | Render     | `batch`, `cleared` (R17)              |
| `crates/crcbl-render/src/skinning.rs`              |      1,262 |  1,592 | Render     | `cpu` (R20)                           |
| `crates/crcbl-render/src/probe_capture.rs`         |        453 |    485 | Render     | split: `probe_capture/`, largest 317  |
| `crates/crcbl-render/src/sprite_pass.rs`           |      1,433 |  1,381 | Render     | tests out only (R1)                   |
| `crates/crcbl-shaders/src/probe.rs`                |      1,153 |  1,371 | Render     | `volume` (R22)                        |
| `crates/crcbl-render/src/ssao.rs`                  |      1,359 |    311 | Render     | `settings` (R18)                      |
| `crates/crcbl-render/src/mesh_pool.rs`             |      1,326 |  1,133 | Render     | `free_list` (R19)                     |
| `crates/crcbl-shaders/src/cluster_dag.rs`          |      1,183 |  1,018 | Render     | `codec` (R21)                         |
| `crates/crcbl-render/src/scene.rs`                 |      1,094 |    346 | Render     | leave: small demo scene               |
| `crates/crcbl-render/src/water.rs`                 |      1,081 |    198 | Render     | `bodies` (R23)                        |
| `crates/crcbl-render/src/volumetric.rs`            |      1,072 |      0 | Render     | leave: one pass                       |
| `crates/crcbl-shaders/src/meshlet.rs`              |      1,069 |    730 | Render     | leave: small demo part                |
| `crates/crcbl-shaders/src/ltc.rs`                  |      1,010 |    569 | Render     | `fit` (R24)                           |
| `crates/crcbl/src/engine.rs`                       |      8,048 |  9,057 | Engine     | tests out, modules (E2, E13)          |
| `crates/crcbl/src/screenshot.rs`                   |        616 |      0 | Engine     | done (E3, E14, then four modules)     |
| `crates/crcbl-app/src/present/tests.rs`            |          0 |  3,062 | Engine     | by subject (E4)                       |
| `crates/crcbl-cli/tests/cli.rs`                    |          0 |  3,056 | Engine     | by command (E6)                       |
| `crates/crcbl-app/src/present.rs`                  |      2,830 |      0 | Engine     | four modules (E4, E15)                |
| `crates/crcbl-cli/src/args.rs`                     |      2,641 |  1,299 | Engine     | a module per command (E5)             |
| `crates/crcbl/src/scene_edit.rs`                   |      2,022 |      0 | Engine     | five modules (E7)                     |
| `crates/crcbl-server/src/host.rs`                  |      1,725 |      0 | Engine     | three modules (E8)                    |
| `crates/crcbl-client/src/lib.rs`                   |      1,438 |  1,476 | Engine     | four modules (E9)                     |
| `crates/crcbl/src/debug_console.rs`                |      1,224 |    175 | Engine     | `commands` (E10)                      |
| `crates/crcbl/src/web.rs`                          |      1,187 |    635 | Engine     | `logger`, `exports` (E11)             |
| `crates/crcbl/src/registry.rs`                     |      1,177 |      0 | Engine     | leave: one job                        |
| `crates/crcbl-dx12/src/device.rs`                  |      5,220 |  9,961 | Native GPU | pre-split size; modules               |
| `crates/crcbl/tests/hal_seam_e2e.rs`               |          0 |  9,596 | Native GPU | by subject                            |
| `crates/crcbl-hal/src/null/tests.rs`               |          0 |  5,748 | Native GPU | pre-split size; by subject            |
| `crates/crcbl-vk/src/device.rs`                    |      4,632 |    118 | Native GPU | pre-split size; modules               |
| `crates/crcbl-mtl/src/device.rs`                   |      3,400 |  4,453 | Native GPU | pre-split size; modules               |
| `crates/crcbl-mtl/src/command.rs`                  |      3,517 |    224 | Native GPU | pre-split size; cuts                  |
| `crates/crcbl-hal/src/null.rs`                     |      3,434 |      0 | Native GPU | pre-split size; modules               |
| `crates/crcbl-dx12/src/command.rs`                 |      3,266 |     37 | Native GPU | modules                               |
| `crates/crcbl-vk/src/command.rs`                   |      1,954 |     75 | Native GPU | modules                               |
| `crates/crcbl-hal/src/null/record.rs`              |      1,725 |    332 | Native GPU | pre-split size; modules               |
| `crates/crcbl-mtl/src/binding.rs`                  |      1,514 |  1,649 | Native GPU | pre-split size; cuts                  |
| `crates/crcbl-hal/src/pipeline.rs`                 |      1,546 |    662 | Native GPU | `bindings`, `state`                   |
| `crates/crcbl-vk/src/pipeline.rs`                  |      1,535 |     83 | Native GPU | `bindings`, `graphics`                |
| `crates/crcbl-vk/src/instance.rs`                  |      1,457 |    431 | Native GPU | `surface.rs`, a cut                   |
| `crates/crcbl-hal/src/device.rs`                   |      1,452 |    135 | Native GPU | leave: the seam's traits              |
| `crates/crcbl-mtl/src/swapchain.rs`                |      1,244 |  1,293 | Native GPU | pre-split size; modules               |
| `crates/crcbl-mtl/src/pipeline.rs`                 |      1,291 |      0 | Native GPU | leave: pipelines                      |
| `crates/crcbl-hal/src/capability.rs`               |      1,239 |    680 | Native GPU | `parity`                              |
| `crates/crcbl-dx12/src/pipeline.rs`                |      1,198 |    172 | Native GPU | leave: pipelines                      |
| `crates/crcbl-dx12/src/binding.rs`                 |      1,151 |    655 | Native GPU | `heap`, `plan`, `write`               |
| `crates/crcbl-dx12/src/instance.rs`                |      1,085 |    906 | Native GPU | `surface.rs`                          |
| `crates/crcbl-dx12/src/adapter.rs`                 |      1,068 |    664 | Native GPU | leave: describing an adapter          |
| `crates/crcbl-vk/src/adapter.rs`                   |      1,067 |    967 | Native GPU | leave; a cut                          |
| `crates/crcbl-dx12/src/debug.rs`                   |      1,025 |    524 | Native GPU | leave: device error reports           |
| `crates/crcbl-shell/tests/wayland_e2e.rs`          |          0 |  5,349 | Shell      | by subject (S20)                      |
| `crates/crcbl-shell/src/wayland.rs`                |      5,156 |    632 | Shell      | modules (S7)                          |
| `crates/crcbl-shell/tests/x11_e2e.rs`              |          0 |  4,567 | Shell      | by subject (S21)                      |
| `crates/crcbl-shell/tests/win32_e2e.rs`            |          0 |  4,027 | Shell      | by subject (S22)                      |
| `crates/crcbl-shell/src/win32/shell/tests.rs`      |          0 |  3,495 | Shell      | by subject (S13)                      |
| `crates/crcbl-shell/tests/appkit_session.rs`       |          0 |  3,149 | Shell      | by subject (S23)                      |
| `crates/crcbl-x11/src/ffi.rs`                      |      2,805 |     97 | Shell      | split (S3)                            |
| `crates/crcbl-shell/src/win32/shell.rs`            |      2,372 |      0 | Shell      | split (S12)                           |
| `crates/crcbl-shell/src/headless.rs`               |      2,345 |  2,021 | Shell      | tests out, split (S10)                |
| `crates/crcbl-shell/src/win32/ffi.rs`              |      2,147 |    506 | Shell      | split (S11)                           |
| `crates/crcbl-shell/src/appkit/shell.rs`           |      2,108 |    281 | Shell      | tests out, split (S16)                |
| `crates/crcbl-shell/src/x11/e2e.rs`                |      1,931 |      0 | Shell      | split (S6)                            |
| `crates/crcbl-shell/src/wayland/e2e.rs`            |      1,564 |      0 | Shell      | split (S8)                            |
| `crates/crcbl-shell/src/web.rs`                    |      1,554 |  1,161 | Shell      | tests out, `shim` (S2)                |
| `crates/crcbl-shell/src/appkit/view.rs`            |      1,551 |    119 | Shell      | split (S17)                           |
| `crates/crcbl-x11/src/randr.rs`                    |      1,383 |     57 | Shell      | leave: one extension                  |
| `crates/crcbl-x11/src/connection.rs`               |      1,378 |    254 | Shell      | errors out (S4)                       |
| `crates/crcbl-shell/src/win32/proc.rs`             |      1,338 |    463 | Shell      | split (S14)                           |
| `crates/crcbl-shell/src/appkit/window.rs`          |      1,290 |     74 | Shell      | split (S18)                           |
| `crates/crcbl-shell/src/lib.rs`                    |      1,276 |      0 | Shell      | leave: the `Shell` trait              |
| `crates/crcbl-shell/src/x11.rs`                    |      1,177 |    115 | Shell      | split (S5)                            |
| `crates/crcbl-shell/src/x11/shell.rs`              |      1,170 |      0 | Shell      | leave: the seam impl; a cut (S5)      |
| `crates/crcbl-shell/src/win32/input.rs`            |      1,107 |      0 | Shell      | split (S15)                           |
| `crates/crcbl-shell/src/appkit/ffi.rs`             |      1,054 |      0 | Shell      | leave: one set of bindings            |
| `crates/crcbl-shell/src/linux/xkb.rs`              |      1,047 |    217 | Shell      | loading out (S9)                      |
| `crates/crcbl-shell/src/appkit/session_support.rs` |      1,035 |      0 | Shell      | leave: one job                        |
| `crates/crcbl-ui/src/menu.rs`                      |      2,661 |  2,483 | Libraries  | split                                 |
| `crates/crcbl-phys/src/world.rs`                   |      2,472 |  1,484 | Libraries  | split                                 |
| `crates/crcbl-ui/src/draw_list.rs`                 |      2,124 |      0 | Libraries  | split                                 |
| `crates/crcbl-scene/src/gltf_import.rs`            |      1,944 |      0 | Libraries  | split                                 |
| `crates/crcbl-phys/src/system.rs`                  |      1,834 |  1,353 | Libraries  | split                                 |
| `crates/crcbl-input/src/lib.rs`                    |      1,811 |  1,541 | Libraries  | split                                 |
| `crates/crcbl-image/src/svg/render.rs`             |      1,715 |      0 | Libraries  | split                                 |
| `crates/crcbl-ui/src/tree/mod.rs`                  |      1,655 |      0 | Libraries  | split                                 |
| `crates/crcbl-steam/src/ffi/structs.rs`            |      1,564 |    584 | Libraries  | leave: a declarative list             |
| `crates/crcbl-image/src/jpeg.rs`                   |      1,442 |  1,144 | Libraries  | split                                 |
| `crates/crcbl-scene/src/gltf_render.rs`            |      1,339 |  1,431 | Libraries  | split                                 |
| `crates/crcbl-phys/src/character.rs`               |      1,421 |    841 | Libraries  | split                                 |
| `crates/crcbl-phys/src/contact/mod.rs`             |      1,365 |      0 | Libraries  | split                                 |
| `crates/crcbl-scene/src/scn.rs`                    |      1,324 |      0 | Libraries  | split                                 |
| `crates/crcbl-ui/src/style/property.rs`            |      1,299 |    718 | Libraries  | split                                 |
| `crates/crcbl-audio/src/mixer.rs`                  |      1,184 |  1,288 | Libraries  | split                                 |
| `crates/crcbl-net/src/delta.rs`                    |      1,066 |  1,250 | Libraries  | split                                 |
| `crates/crcbl-core/src/log.rs`                     |      1,208 |    503 | Libraries  | split                                 |
| `crates/crcbl-ui/src/tree/focus/mod.rs`            |      1,144 |      0 | Libraries  | split                                 |
| `crates/crcbl-steam/src/callbacks.rs`              |      1,131 |    277 | Libraries  | leave: one table                      |
| `crates/crcbl-phys/src/broadphase.rs`              |      1,119 |    685 | Libraries  | leave: one BVH                        |
| `crates/crcbl-store/src/web/opfs.rs`               |      1,114 |    571 | Libraries  | split                                 |
| `crates/crcbl-ui/src/grid_drag/mod.rs`             |      1,080 |      0 | Libraries  | split                                 |
| `crates/crcbl-ui/src/console/panel.rs`             |      1,065 |      0 | Libraries  | split                                 |
| `crates/crcbl-ui/src/font/mod.rs`                  |      1,041 |    143 | Libraries  | split                                 |
| `crates/crcbl-phys/src/contact/joint/mod.rs`       |      1,030 |    125 | Libraries  | split                                 |
| `crates/crcbl-steam/src/ffi/manifest.rs`           |      1,016 |     59 | Libraries  | leave: a declarative list             |
| `crates/crcbl-phys/src/contact/solver.rs`          |      1,004 |     70 | Libraries  | leave: one solver                     |
| `apps/horde/src/game/tests.rs`                     |          0 |  4,490 | Apps       | split by subject (A1)                 |
| `apps/horde/src/game.rs`                           |      4,143 |      0 | Apps       | nine modules (A2)                     |
| `apps/sundial/tests/golden.rs`                     |          0 |  4,047 | Apps       | split by claim (A3)                   |
| `apps/asteroids/src/game.rs`                       |      2,424 |  2,778 | Apps       | split (A6)                            |
| `apps/viewer/src/app.rs`                           |      1,975 |  2,587 | Apps       | `documents`, `boot` (A7)              |
| `apps/editor/src/app.rs`                           |      2,451 |      0 | Apps       | split (A4)                            |
| `apps/editor/src/panel.rs`                         |      2,121 |    620 | Apps       | split (A5)                            |
| `apps/towers/src/game.rs`                          |      1,919 |  1,076 | Apps       | split (A8)                            |
| `apps/breakout/src/game.rs`                        |      1,506 |  1,795 | Apps       | `intent` (A11)                        |
| `apps/towers/src/app.rs`                           |      1,531 |  1,117 | Apps       | `controls`, `boot` (A9)               |
| `apps/breach/src/game.rs`                          |      1,517 |    753 | Apps       | `intent`, `warmup`, `view` (A10)      |
| `apps/options/src/app.rs`                          |      1,429 |  1,938 | Apps       | `rows` (A15)                          |
| `apps/puppet/src/map.rs`                           |      1,533 |  1,011 | Apps       | `draw` (A12)                          |
| `apps/viewer/src/gpu.rs`                           |      1,444 |  1,033 | Apps       | `reload` (A14)                        |
| `apps/lantern/src/room.rs`                         |      1,442 |  1,402 | Apps       | leave: one authored room              |
| `apps/shard/src/game.rs`                           |      1,328 |    837 | Apps       | leave: one simulation                 |
| `apps/flappy/src/game.rs`                          |      1,307 |  1,191 | Apps       | leave: one simulation                 |
| `apps/towers/src/map.rs`                           |      1,301 |    690 | Apps       | `draw` (A13)                          |
| `apps/orbit/src/game.rs`                           |      1,300 |    327 | Apps       | leave: one flight simulation          |
| `apps/shard/src/app.rs`                            |      1,221 |    981 | Apps       | leave: one hosted game                |
| `apps/tumble/src/bridge.rs`                        |      1,087 |    114 | Apps       | leave: one room                       |
| `apps/lantern/src/gpu.rs`                          |      1,019 |    387 | Apps       | leave: one GPU bundle                 |
| `apps/breach/src/app.rs`                           |      1,017 |    897 | Apps       | leave: one hosted game                |
| `web/tools/browser-e2e.mjs`                        |          0 | 11,995 | Web and CI | by group and feature (C3 to C13)      |
| `.github/workflows/ci.yml`                         |      4,489 |      0 | Web and CI | leave: one job graph (C7, C8)         |
| `.github/workflows/pages.yml`                      |      1,396 |      0 | Web and CI | verification out (C2)                 |

## Order of the areas

One area at a time, one writer in the repository at a time.

1. **WebGPU.** The largest file, with a regular shape, and no commit touched its
   large files in the month before this plan.
2. **Render.** `forward.rs` is the next largest, and the most planned features
   land there: the [first-person rendering](first-person-rendering.md),
   [decals](decals.md), [transparency](transparency.md), [water](water.md),
   [grass](grass.md), [hair](hair.md) and [tessellation](tessellation.md) plans
   add to these files.
3. **Engine.** `engine.rs` and `screenshot.rs`; the [replay](replay.md),
   [prediction and lag compensation](prediction.md), [android](android.md) and
   [profiler](profiler.md) plans add to these crates.
4. **Native GPU.** The backends are apart from each other. D3D12 has resumed for
   defects and Metal stays deferred ([backends notes](../backends.md)), so
   D3D12's split goes before its next defect fix. Metal's files are split now
   too (owner, 2026-12-26). Moving `crcbl-hal`'s `pipeline.rs` needs the reading
   tests of slice W1 (see "What breaks silently").
5. **Shell.** Five commits touched its large files in the month before this
   plan. Start when that settles.
6. **Libraries.** Nine files past a limit, eight of them to split; any can go
   alone.
7. **Apps.** Only `crcbl-cli` depends on one (`editor`, which depends on three
   demos).
8. **Web and CI.** Last: `ci.yml` had ten commits in that month, and a workflow
   change can only be proven by running it.

Against the other plans: a split of an area goes before new feature work in that
area (`AGENTS.md`, "Splitting is a move"). No plan names a file of the WebGPU
area. A plan that adds a stream command (a render feature, or the
[profiler](profiler.md)'s counters) edits `writer.rs`, `reader.rs` and
`gpu-replay.js`, so it waits for WebGPU's move slices or goes before them whole.

Backlog notes each writer folds in: Native GPU's notes went with its retired
plan, and the DX3 one is deleted from the backlog; Shell's `ffi.rs` note is
folded into [shell splits](file-splits-shell.md) and deleted from the backlog;
Engine's note is folded into the engine splits; Web and CI's note that
`browser-e2e.mjs` had outgrown one file is folded into
[web and CI splits](file-splits-web-and-ci.md) and deleted from the backlog;
Render's `mesh.slang` note is answered in
[the rendering record](../rendering.md): each build follows its conditionals, so
the shader stays whole.

## Names across the repository

Before 1.0 a rename keeps no alias. Each is its own commit, with a `Breaking`
entry in the changelog where users see it.

### Environment variables without the `CRCBL_` prefix

Read by the scripts under `web/` and by the Hyprland CI script. An old name left
in a shell or a workflow is silently ignored, so the script then uses its
default: a `SITE_DIR` that no longer counts tests a different site and passes.
So a renamed script refuses `SITE_DIR`, `THREADED_SITE_DIR` and
`THREADED_TARGET_DIR` if one is set, `browser-e2e.mjs` and `probe-e2e.mjs` with
it. `run-browser-e2e.sh` and `run-probe-e2e.sh` set `SITE_DIR` for `build.sh`
themselves, so they change in the same commit. `PORT` and `PROFILE` are names
other tools set: the scripts stop reading them and do not refuse them. The two
`CI_USER_*` names are already required, so an old one fails loudly.

| Old                   | New                             | Set today by            | Area       |
| --------------------- | ------------------------------- | ----------------------- | ---------- |
| `SITE_DIR`            | `CRCBL_WEB_SITE_DIR`            | `pages.yml`, developers | Web and CI |
| `THREADED_SITE_DIR`   | `CRCBL_WEB_THREADED_SITE_DIR`   | developers              | Web and CI |
| `THREADED_TARGET_DIR` | `CRCBL_WEB_THREADED_TARGET_DIR` | developers              | Web and CI |
| `PROFILE`             | `CRCBL_WEB_PROFILE`             | developers              | Web and CI |
| `PORT`                | `CRCBL_WEB_PORT`                | developers (`--serve`)  | Web and CI |
| `CI_USER_UID`         | `CRCBL_CI_USER_UID`             | `ci.yml`                | Web and CI |
| `CI_USER_HOME`        | `CRCBL_CI_USER_HOME`            | `ci.yml`                | Web and CI |

The expected-failure lists are already read under prefixed names. The `HYPR_*`
and `SWAY_*` variables of the compositor scripts pass between sourced files and
none is exported ([shell splits](file-splits-shell.md)), so none is renamed.

### CLI flags

`crcbl sim --tick-rate` becomes `--tick-hz`, the spelling of the engine's own
flag and every sample's, with the unit in the name (Engine area). The names
behind it follow: `DEFAULT_SIM_TICK_RATE`, `SimArgs::tick_rate`, `MAX_TICK_RATE`
(in `crcbl-cli`, and the public one in `crcbl::args`) and the `tick-rate` lookup
in `docgen.rs`. An old flag is refused as unknown, so the flag is not silent.
The `tick_rate` key of `sim --json` and `replay --json` is renamed with it (the
engine splits); a script that reads the old key gets nothing and no error.

### Config keys

Settings keys are dotted TOML, which the project section of `AGENTS.md` keeps.
The engine splits audited the catalogue and renames `engine.video.fov`.

## Rust idiom across the repository

Counted at `4636a2e4`. Each area fixes its own share, after its moves.

| Finding                                                                   | Count | How counted                                                             |
| ------------------------------------------------------------------------- | ----: | ----------------------------------------------------------------------- |
| Shared clippy lints not in `[workspace.lints.clippy]`                     |     8 | read of the root `Cargo.toml`                                           |
| `mod.rs` files under `src/`, beside files that sit as `x.rs` next to `x/` |    31 | `git ls-files 'crates/*/src/*mod.rs' 'apps/*/src/*mod.rs'`              |
| `#[allow]` attributes with no `reason`, of 264                            |   252 | a read of each attribute's whole text; `git grep '\[allow('` finds them |
| `.unwrap()` in production lines, not audited for input                    |    78 | the survey's test-block rule                                            |
| `fn get_…` in `src/`                                                      |    35 | `git grep -E '\bfn get_[a-z]' -- 'crates/*/src/*.rs' 'apps/*/src/*.rs'` |
| Hand-written `impl Error` outside test code, in `crates/*/src`            |    94 | `impl … Error for` lines, less the one in a test module                 |

- The eight lints are `or_fun_call`, `unused_peekable` (both `deny`),
  `assigning_clones`, `format_push_string`, `manual_let_else`, `map_unwrap_or`,
  `use_self` and `redundant_pub_crate`. How much they find is not known: clippy
  was not run for this plan. Turning them on is one refactor of its own, after
  the last area's moves, since it edits files everywhere.
- `mod.rs` becomes `x.rs`, the style of most of the tree, done by each area as
  its first slice. It is a `git mv` with no content change except in four files
  with relative include paths. In `crcbl-image`'s `webp`, `crcbl-shell`'s `web`
  and `crcbl-ui`'s `font` they lose one level; in `crcbl-ui`'s `style`,
  `include_str!("default.css")` becomes `"style/default.css"`.
- `AGENTS.md` asks every error type to derive `crcbl_error::Error`. The 94
  hand-written impls are in `crcbl` (18), `crcbl-input` (8), `crcbl-ui` (7),
  `crcbl-anim` (6), `crcbl-phys` (5), `crcbl-sprite` (5), `crcbl-core`,
  `crcbl-shaders` and `crcbl-x11` (4 each), `crcbl-app`, `-audio`, `-client`,
  `-net`, `-server`, `-vfx` and `-wl-scanner` (3 each), `crcbl-console`, `-ecs`
  and `-wayland` (2 each), and `crcbl-golden`, `-jobs`, `-mixer`, `-ragdoll`,
  `-rand` and `-store` (1 each). The apps hold 20 more. No area's slices convert
  them: it is one change of its own, after the last area's moves. Users see no
  change to variants, fields or `From`. The impls of `crcbl-x11`,
  `crcbl-wayland` and `crcbl-wl-scanner` leave `source()` at `None`, and it
  stays so only if no field is marked: `#[from]` or `#[source]` alone would
  print the inner text twice in a chain where `Display` already includes it. So
  `Error::Connection`, `Error::Protocol` and `ScanError::Xml` take
  `#[error(transparent)]`, and the `error` field of `ConnectError::Failed` stays
  unmarked. The other crates' `source()` methods were not read.
- No `static mut`, `once_cell` or `lazy_static` was found, and no third-party
  error crate.

## What breaks silently here

- **Tests that read source files as text.** A split moves what they read. Some
  go red, and some would pass over less than before. `crcbl-webgpu`
  (`js_mirror.rs`, `probe.rs`, `hal/tests.rs`) reads its own files,
  `web/engine/*.js` and three `crcbl-hal` files, `pipeline.rs` among them.
  `crcbl-cli`'s `docgen.rs` reads `args.rs`. `crcbl-render` and `crcbl-shaders`
  read their own sources (`sky_pass.rs`, `water.rs`, `grass.rs`, `atmosphere.rs`
  and the drift tests over `shaders/`). `crcbl-sample-test` reads
  `browser-e2e.mjs`. `crcbl-shell`'s web module reads `shell.js`.
- **Test filters by module path:** `.config/nextest.toml` names
  `win32::shell::tests::` and the ten `mesh_e2e` price tests by module and test
  name, and `cron.yml` names `connection::tests::libxcb::`. A moved test leaves
  its group and nothing reports it. The price tests are named exactly, so a
  renamed one does too.
- **The syntax check and copy lists:** the `node --check` step of `pages.yml`
  checks only the first file named and passes a broken ES module, so it proves
  almost nothing until slice W13; `run-render-harness-e2e.sh` copies engine
  files by name.
- **Paths in docs:** `tools/check-doc-citations.sh` fails on a backticked path
  that no longer exists. It does not check symbol names, so a doc that says
  where a function lives goes stale quietly.
- `include_str!` and `#[path]` resolve from the file; `file!`, `module_path!`,
  log targets and profiler sites follow the code; "above" and "below" in
  comments stop being true.

## Checks

Per slice, the light gate: `cargo fmtv`, and clippy and the tests of the crates
touched. A move adds the proofs of `AGENTS.md`: the line comparison, shown to
catch a planted change, and the test names before and after.

Before a slice lands, the whole list in `AGENTS.md`, "This project". A local
Linux run compiles no macOS, Windows or `wasm32` code: cross-lint what the
machine can, as the `linux` and `wasm32` jobs do. Only CI proves the macOS and
Windows runs, the browser gates of `pages.yml` and the device suites. Both
`ci.yml` and `pages.yml` run on a pull request or by `workflow_dispatch`, so a
branch gets that verdict before it lands.

## Decisions for the owner

Each area file lists its own. For the whole work:

1. **Start when, and in what order?** The owner started the splits on
   2026-12-24, in the order above, WebGPU first.
2. **The lints: with the splits or after?** Recommended: after, as one change,
   so that no move carries lint fixes.
3. **Refuse the old environment names?** Recommended: `SITE_DIR` and
   `THREADED_*` for one release, since a silently ignored one gives a passing
   run of the wrong site; `PORT` and `PROFILE` not.
4. **Do `crcbl-x11`, `crcbl-wayland` and `crcbl-wl-scanner` take `crcbl_error`,
   or does the rule get an exception for them?** Their manifests say they have
   no dependencies on purpose. `crcbl-error` is a proc macro that depends on
   `syn`, `quote` and `proc-macro2`, and adds nothing at run time. dsplr's lock
   file already holds all three, but `crcbl-error` itself is new to it.
   `crcbl-shell` already depends on `crcbl-error`, yet its build script, which
   runs the scanner, would then wait for `syn` (unmeasured). Recommended: take
   it, and reword the three manifest comments.
