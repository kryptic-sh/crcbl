# 63 — Files into modules: WebGPU

**Status:** planned 2026-12-23, on the owner's request. Nothing is done. The
frame, the sizes and the checks every area shares are in
[62-file-splits.md](62-file-splits.md).

The area is one format written twice. `crcbl-webgpu` encodes the command stream
and its JavaScript half under `web/engine/` decodes and replays it; tests in
each language read the other's source. One writer has to hold both.

## What was read

- Read, with doc comments stripped: every Rust source file of the crate except
  `probe.rs` and the test-only `js_mirror.rs`.
- Read in part: `probe.rs` (the module doc, one probe's fixtures, several state
  machines and methods, the start of `shim`, the drift tests) and the parts of
  `js_mirror.rs` that parse files. The rest of `probe.rs` was outlined and
  compared by script.
- Outlined by item only, not read line by line: `hal/tests.rs`,
  `tests/stream.rs` and every JavaScript file. A slice on one of these reads it
  whole first, and reports a seam that does not hold.

## `probe.rs`: split it, and delete one duplicate

The backlog asked whether to split `probe.rs` or delete the parts that the
shipped backend replaced. Following the calls:

- Every one of `shim`'s 181 exports is named by `web/engine/gpu-probe.js` or by
  the probe gate's scripts.
- `probe-groups.mjs` imports those helpers, `probe-e2e.mjs` runs it, and
  `pages.yml` runs that through `web/run-probe-e2e.sh`.
- The probes encode through `StreamWriter` directly. That is what lets each one
  hold a single command's effect to an exact value: a stencil reference, a
  resolve, a query. The demo gates and the render harness compare whole frames
  and do not replace them.
- The adapter and device probes already use the backend's own `AdapterProbe` and
  `DeviceProbe`, and `run_parity` builds a real `WebGpuDevice`.

So nothing in it is dead. One thing was replaced: the private enum
`SurfaceCapsProbe` in `probe.rs` repeats the public `instance::SurfaceCapsProbe`
that the open future now uses. They differ in visibility, two extra methods and
one message. That copy goes (W2). The rest is split.

A second finding shrinks it more than the delete does. Of the 21 enums in
`probe.rs`, 17 follow one shape: once comments are stripped, 13 of them,
`ReadbackProbe` among them, are identical line for line apart from the name, and
the other four add an `Unsupported` variant. The `impl` blocks of all 17 are
identical, and so are their `*_bytes` methods (W3).

### The modules

Each probe is one module holding its state codes, fixtures, the mapping from its
state to those codes, a state enum of its own only where its shape differs (the
timestamp, pass-span and occlusion-values ones), its own `impl Probe` block, its
exports in a `pub mod shim`, and its tests in `probe/<module>/tests.rs`.
`probe.rs` keeps the module doc with the `# Exports` table, `Probe`, `new`,
`channel`, `drain`, the thread-local, `unorm8`, the shared state type of W3 and
the handle `const fn` of W2. Its `pub mod shim` re-exports each module's `shim`
with a glob, and `probe.rs` re-exports each module's `pub` items the same way,
since `crcbl_webgpu::probe::*` is a public path. The items keep their
indentation inside `shim`, so the move retypes nothing.

Sizes are production and test lines, assigned by item name, so they are
approximate. They are of the file as it is, before W2 and W3 shrink it.

| Module under `probe/` | Sizes     | Module           | Sizes       |
| --------------------- | --------- | ---------------- | ----------- |
| `limits`              | 60 / 0    | `reconfigure`    | 510 / 270   |
| `adapter`             | 200 / 190 | `indirect_draw`  | 780 / 320   |
| `device`              | 210 / 260 | `depth`          | 470 / 260   |
| `surface_caps`        | 320 / 210 | `stencil`        | 770 / 370   |
| `resources`           | 510 / 300 | `msaa`           | 720 / 340   |
| `pipelines`           | 960 / 330 | `occlusion`      | 620 / 300   |
| `readback`            | 470 / 80  | `timestamp`      | 320 / 120   |
| `draw`                | 530 / 270 | `pass_span`      | 580 / 240   |
| `dispatch`            | 600 / 290 | `clamp`          | 790 / 340   |
| `dispatch_indirect`   | 650 / 470 | `first_instance` | 950 / 450   |
| `copy_chain`          | 670 / 300 | `texture_sample` | 1,050 / 310 |
| `fill`                | 530 / 190 | `bc_sample`      | 980 / 540   |
| `present`             | 530 / 340 | `parity`         | 290 / 130   |

`limits` holds `LIMIT_COUNT` and `granted_limits`, which the adapter's and the
device's exports share. The five `probe_sampled_quad_*` functions stay in
`texture_sample`, and `bc_sample` uses them from there. The test harness
(`take_frame`, `deliver`, `granted`, `open_device`) goes to `probe/tests.rs`,
and the three drift tests to `probe/tests/drift.rs`. `probe.rs` ends at about
1,000 lines, most of them the module doc.

## The other files

| File                     | Verdict                                                                                                                                                                                                                                                          |
| ------------------------ | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `hal/device.rs`          | `hal/pending.rs` (`WebGpuPendingDevice`), `hal/tracking.rs` (the readback, error and query queues and the `*State` structs), `hal/checks.rs` (every `check_*`). `impl Device` stays one block; its long bodies are cut after (W18)                               |
| `writer.rs`              | `writer/fields.rs` (the `put_*` of `ByteWriter`), `resources.rs` (create and destroy), `passes.rs` (recording, draws, queries), `transfer.rs` (copies, barriers, submit, readback), `session.rs` (adapter, device, surface, swapchain); the type and header stay |
| `reader.rs`              | `reader/fields.rs` (the `read_*` of `ByteReader`); `StreamReader` stays, its `decode_command` cut after                                                                                                                                                          |
| `reply.rs`               | `reply/writer.rs` and `reply/reader.rs`; `Reply` and `SurfaceCapsFailure` stay                                                                                                                                                                                   |
| `hal/tests.rs`           | `hal/tests/` by its own sections: `open`, `surfaces`, `validation`, `recording`, `readback`, `queries`, `refusals`, `swapchain`; the fixtures stay                                                                                                               |
| `tests/stream.rs`        | `tests/stream/main.rs` with `resources`, `bindings`, `pipelines`, `transfers`, `malformed`; `corpus` by `#[path]`. The test binary keeps its name                                                                                                                |
| `tag.rs`                 | Leave. Every part of it is a lookup table, which the size rule exempts, and `js_mirror.rs` pins its contents                                                                                                                                                     |
| `command.rs`             | Leave: one enum and its `name`, which stays whole                                                                                                                                                                                                                |
| `js_mirror.rs`, `web.rs` | Leave: under their limits, one responsibility                                                                                                                                                                                                                    |
| `gpu-replay.js`          | First the free functions and tables above `Replayer` into `gpu-replay/` (`features`, `usage`, `format`, `binding`, `sampler`, `pipeline-state`, `copy`, `limits`, `surface-caps`, `errors`, `handles`); then the class (W19 to W21)                              |
| `gpu-probe.js`           | `gpu-probe/`, one module per probe, named as in Rust in kebab case; `LIMIT_ROWS`, `readLimitTable` and the `join*` helpers go to `limits.js`; `gpu-probe.js` re-exports, so its importers do not change                                                          |
| `gpu-stream.js`          | `gpu-stream/tables.js` (enum and bit tables), `reader.js` (`ByteReader`, `StreamDecodeError`), `decode.js` (`decodeCommand`)                                                                                                                                     |
| `gpu-reply.js`           | Leave: one responsibility, the reply encoder                                                                                                                                                                                                                     |
| `probe-groups.mjs`       | `probe-groups/`, one module per probe, named as in Rust in kebab case; it is one function today, so this is a cut (W22)                                                                                                                                          |
| `gpu-replay.mjs`         | The stubs to `gpu-replay/stubs.mjs` (a move), then `main` by its sections (W17)                                                                                                                                                                                  |
| `stream-decode.mjs`      | Under the test limit; only its `main` is cut (W23)                                                                                                                                                                                                               |

## Long functions

By the frame's threshold:

- **Cut at their steps:** `decode_command` in `reader.rs` and `decodeCommand` in
  `gpu-stream.js`, by the command families `tag.rs` declares; `runProbeGroups`,
  by group; `main` in `gpu-replay.mjs`, at its section comments; `main` in
  `stream-decode.mjs`.
- **Leave:** `request_first_instance`, `request_bc_sample` and
  `request_texture_sample` record one frame each, top to bottom, with no step
  that has few inputs and one result. `#replayEach` is a dispatch switch.
  `#createGraphicsPipeline` and `stubDevice` build one object. `stream_mirror`
  in `js_mirror.rs` is a table, and `check_file` and the bit-field test beside
  it walk one. `decodeOneReply` is one switch. The long tests in `hal/tests.rs`
  and `tests/stream.rs` are lists of cases.

In `gpu-replay.mjs` and `probe-groups.mjs` the cuts have to pass state along:
later groups read the device that group G opened. The writer lists the shared
values before cutting.

## Names

| Old                                                                                     | New                                         | Kind                         | Who sees it                  |
| --------------------------------------------------------------------------------------- | ------------------------------------------- | ---------------------------- | ---------------------------- |
| `AdapterProbe`                                                                          | `AdapterRequest`                            | public type                  | users of the published crate |
| `DeviceProbe`                                                                           | `DeviceRequest`                             | public type                  | users of the published crate |
| `instance::SurfaceCapsProbe`                                                            | `SurfaceCapsRequest`                        | public type                  | users of the published crate |
| `PROBE_UNASKED` to `PROBE_UNDECODABLE`                                                  | `ADAPTER_*`, and JS `ADAPTER`               | state codes                  | crate users and the gate     |
| `…_probe_state`, `_text_*`, `_features_lo`, `_features_hi`, `_max_image_2d`, `_limit_*` | `…_probe_adapter_…`                         | the adapter's wasm exports   | crate users and the gate     |
| `CAPS_*`, JS `CAPS`, `capsStateName`                                                    | `SURFACE_CAPS_*`                            | state codes                  | crate users and the gate     |
| `COPYCHAIN_*`, `PROBE_COPYCHAIN_*`, `…_probe_copychain*`                                | `COPY_CHAIN_*`, `…_probe_copy_chain*`       | codes, fixtures, exports     | crate users and the gate     |
| `RECONFIG_*`, `PROBE_RECONFIG_*`                                                        | `RECONFIGURE_*`                             | codes, fixtures              | crate users and the gate     |
| `INDIRECT_*`, `PROBE_INDIRECT_*`, `…_probe_indirect*`                                   | `INDIRECT_DRAW_*`, `…_probe_indirect_draw*` | codes, fixtures, exports     | crate users and the gate     |
| `COMPUTE_*`, `…_probe_compute*`, `*ComputeProbe`, `computeStateName`                    | `DISPATCH_*`, `*DispatchProbe`              | codes, exports, JS functions | crate users and the gate     |
| `a_indirect_…`, `a_occlusion_…`, `a_msaa_…`                                             | `an_…`                                      | tests                        | nobody                       |

The three types are the backend's own request state machines, not probes, and
`crcbl::screenshot` has an unrelated `DeviceProbe`. A user changes the import;
an old name is a compile error. A probe's names follow its module. The `compute`
probe is the one that dispatches, and its fixtures are already
`PROBE_DISPATCH_*`; `compute_pipeline` and `startComputePipelineProbe` are
another probe and keep their names, and so does `dispatch_indirect`. The state
codes, fixtures and exports are on the public `probe` path, so W25 has a
`Breaking` entry like W24's. No environment variable, flag or config key is in
this area.

## Rust idiom

- **One state machine written 17 times** in `probe.rs`, and a `_reason` string
  beside each in `Probe`, because "undecodable" lives outside the enum. One type
  with that variant replaces the pairs (W3). The public state codes and exports
  stay as they are.
- **The same `const` block for every handle:** a `match Handle::from_bits` with
  a `panic!` arm, counted by
  `grep -c '=> panic!' crates/crcbl-webgpu/src/probe.rs` as 194 lines. One
  `const fn` replaces them (W2).
- **The duplicate `SurfaceCapsProbe`** (W2).
- The crate has no `#[allow]` in `src/`. The mutex `expect`s in `hal/device.rs`
  state invariants. Nothing else was found in what was read. Clippy's shared
  lints were not run: that is the frame's decision 2.

## Slices, in build order

Moves first, then cuts, then renames, then idiom, with two exceptions. W1 is a
refactor that the moves need. W2 and W3 remove the duplicates from `probe.rs`
first, so that the moves carry less and no copy is spread over 26 modules. Each
slice is one source file. A slice with many modules is one commit per module,
made by one script driven by item names that stops at an item it does not know.
A slice that both moves and cuts does each in its own commit.

Every move is proven by the line comparison and the test names before and after.
The added proofs are named below.

1. **W1: the reading tests take a list of files.** First, in a commit of its
   own, `hal/mod.rs` becomes `hal.rs`, the frame's module style. Then, in
   `js_mirror.rs` and the drift tests of `probe.rs`, each `include_str!` becomes
   a list of files, and one test per split directory fails when a `.rs` or `.js`
   file there is missing from its list. `writer_flag_sites` learns
   `pub(super) fn`, which the moved `put_*` helpers need. Panic messages name
   the file read. Proof: every pinned count unchanged (181 exports, 153 and 26
   and 158 in the probe mirror, 270 and 231 for `tag.rs`); a file left out of a
   list turns the new test red.
2. **W2: `probe.rs`: delete its `SurfaceCapsProbe`** for the public one, and
   write the handle `const fn`. Proof: the surface-capability tests, group I of
   the gate, and the handle-generation tests.
3. **W3: `probe.rs`: one probe state type** for the readback-shaped enums. It
   holds the states all 17 share. `Unsupported` stays outside it, in the four
   probes that have a code for it, and each probe keeps its own mapping to its
   codes, since the numbers differ: `READBACK_FAILED` is 6, while
   `MSAA_UNSUPPORTED` is 6 and `MSAA_FAILED` is 7. One commit per probe if the
   reason strings differ. Proof: the state tests build and compare the private
   enums by name, so only those names change, assertion by assertion, and no
   expected state or code does; a mutated arm turns one red for each probe.
4. **W4: `probe.rs`, the harness, drift tests and request probes:** `limits`,
   `adapter`, `device`, `surface_caps`, `resources`, `pipelines`. Needs the
   browser gate: only it reads the limit rows in the order both sides write
   them.
5. **W5: `probe.rs`, the readback probes:** `readback`, `draw`, `dispatch`,
   `dispatch_indirect`, `copy_chain`, `fill`, `present`, `reconfigure`,
   `indirect_draw`.
6. **W6: `probe.rs`, the rest:** `depth`, `stencil`, `msaa`, `occlusion`,
   `timestamp`, `pass_span`, `clamp`, `texture_sample`, `bc_sample`,
   `first_instance`, `parity`. W4 to W6 each keep 181 exports and the gate's
   group letters, and compare the sorted `__crcbl_web_gpu_probe*` names.
7. **W7: `hal/device.rs`:** `pending`, `tracking`, `checks`. This leaves the
   file at about 1,500 lines; W18 takes it lower.
8. **W8: `writer.rs`,** and its list in W1's test in the same commits. The
   frozen list of flag sites is matched by method and field, not by position, so
   it does not change.
9. **W9: `reader.rs`:** move `reader/fields.rs`, then cut `decode_command`. A
   family no helper claims still answers the unknown-tag error. Proof: the
   pieces put back equal the old function; the round-trip and malformed-stream
   tests.
10. **W10: `reply.rs`,** its writer and reader.
11. **W11: `hal/tests.rs`** by section. `SHELL_JS`'s path gains one `../`.
12. **W12: `tests/stream.rs`** by section.
13. **W13: make the syntax check able to fail.** `pages.yml` runs `node --check`
    over globs, and Node checks only the first file named and passes a broken ES
    module in a `.js` file when no `package.json` sets the type. The step
    becomes a loop over `git ls-files 'web/*.js' 'web/*.mjs'` running
    `node --input-type=module --check < "$f"` for each, which also reaches new
    subdirectories and `web/harness/` and `web/jobs/`, and fails on an empty
    list. `web/README.md`'s line is corrected with it. Proof: a planted syntax
    error in a file that is not first turns the step red once.
14. **W14: `gpu-probe.js`** into `gpu-probe/`, and add it to W1's list. Proof:
    the two mirror tests, and the browser probe gate, for the limit row order.
15. **W15: `gpu-replay.js`, the tables and free functions.** The same commit has
    `web/run-render-harness-e2e.sh` copy directories, since it copies engine
    files by name. Proof: the `ok` lines of `gpu-replay.mjs` are the same set;
    the render-harness and probe gates.
16. **W16: `gpu-stream.js`:** move into `gpu-stream/`, then cut `decodeCommand`
    by family. `tables.js` imports `../gpu-reply.js`, so `REPLY_MODULE` in
    `js_mirror.rs` changes with it. Proof: `stream-decode.mjs`, the transport
    check and the mirror tests.
17. **W17: `gpu-replay.mjs`:** move the stubs, then cut `main`. Proof: the same
    set of `ok` lines.
18. **W18: cut the long bodies of `impl Device`:** the swapchain methods into
    inherent methods in `hal/swapchain.rs`, and `supports` into one inherent
    method beside its refusal strings. Proof: `hal/tests` and the parity probe.
19. **W19: give `Replayer` one state object.** Its `#private` fields cannot be
    reached from another file, and public fields of the same names would collide
    with the getters (`get replies()` answers bytes), which `liveObjects` also
    walks to find the handle tables. So the getters stay, and the fields move
    into one private `#state` object. `gpu-replay.mjs` counts
    `= new HandleTable();` in the source, so its pattern follows the new
    spelling, and still has to count every table. Proof: the same set of `ok`
    lines; a table without a getter still turns the census check red.
20. **W20: `Replayer`'s first families** into modules of functions that are
    given the state object: `presentation`, `resources`, `bind-groups`,
    `pipelines`.
21. **W21: the other families:** `passes`, `transfers`, `queries`,
    `error-scopes`. W20 and W21 are proven by the same `ok` lines and the
    browser gates.
22. **W22: cut `runProbeGroups`** into `probe-groups/`. Proof: the same set of
    check names in the gate's log; its script already fails when a group letter
    or a named check is missing.
23. **W23: cut `main` in `stream-decode.mjs`.** Proof: the same set of `ok`
    lines.
24. **W24: rename the three request types.** `Breaking` in the changelog.
25. **W25: rename the state codes, fixtures and exports,** Rust and JavaScript
    in one commit per probe, with the module doc's `# Exports` table. The
    `a_indirect`, `a_occlusion` and `a_msaa` test names are a commit of their
    own. `Breaking` in the changelog. Proof: the drift tests and the probe gate.

The JavaScript slices could go to a second writer after W1, but the repository
rule of one writer at a time makes them follow.

## What breaks silently

- **The drift tests.** Until W1, `probe.rs`'s tests read only `probe.rs` and
  `js_mirror.rs` only the files it names. The pinned counts turn a plain move
  red, but a new module that is never added to a list is simply not checked.
  That is why W1 has a completeness test.
- **`pages.yml`'s `node --check`** checks almost nothing today, so it proves no
  JavaScript slice until W13.
- **The render harness copies four engine files by name.** A new module is
  missing from that site; the gate fails in CI, not locally.
- **Engine URLs carry no version.** More modules mean that after a deploy a
  browser can hold more mixed old and new files.
- **Nine doc links in `probe.rs` name the module doc** as `self#…` or `super`.
  In a child module they point at the child's page, and `cargo doc` does not
  check the part after `#`. The move rewrites them to `crate::probe`.
- **`web/build.sh` copies `web/` recursively**, so the demos need nothing. The
  probe page imports `/engine/gpu-probe.js` by URL, which stays.
- **`hal/channel.rs` has `wasm32` arms** and the exports are `no_mangle` only
  there: lint with `--target wasm32-unknown-unknown` after W4 to W6.
- `docs/notes/backends.md` and `docs/notes/browser.md` name files and symbols of
  this area. The paths stay valid; a symbol that moved makes the sentence wrong,
  so each slice greps them.
- `gpu-probe.js` cites `probe.rs` in each table's comment. A move updates them.

## Checks

The frame's, plus for this area: `node web/tools/gpu-replay.mjs`,
`node web/tools/stream-decode.mjs`, `node web/tools/reply-encode.mjs`,
`node web/tools/stream-transport.mjs`, the `wasm32` clippy of the `wasm32` job,
and `web/run-probe-e2e.sh`, `web/run-render-harness-e2e.sh` and
`web/run-browser-e2e.sh`. The browser gates need Chromium with a WebGPU adapter;
where the machine cannot run them, a pull request or a dispatched `pages.yml`
run does before the slice lands.

## Order against other work

No plan and no open branch names a file of this area. A feature that adds a
stream command edits the writer, the reader and both JavaScript decoders, so it
lands before W8 or after W21.

## Left alone, and decisions for the owner

- **The exports stay in every shipped wasm.** The gate loads a shipped demo's
  module on purpose. Moving them behind a cargo feature would test another
  build.
- **The probe constants stay `pub`.** Only the module's own code uses them, but
  `js_mirror.rs` finds them by their `pub const` spelling.
- **`tag.rs` stays one file** at about 2,100 production lines, under the lookup
  table exemption. To split it, the enum-code functions would go to
  `tag/codes.rs`, with W1's lists. Recommended: leave.

For the owner:

1. **Split `probe.rs` and delete only the duplicate enum?** Recommended: yes.
   The alternative, deleting probes whose commands the demos also send, loses
   the exact-value checks.
2. **Rename the three public types (W24) and the probe's public codes, fixtures
   and exports (W25)?** Recommended: yes, before 1.0.
3. **Split `Replayer` (W19 to W21)?** W19 is the one slice that changes how a
   shipped JavaScript object is built. Recommended: yes; the alternative leaves
   a file of about 5,500 lines.
