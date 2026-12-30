# File splits: Native GPU

**Status:** planned 2026-12-23, on the owner's request. All non-Metal slices
(`N1`–`N14`, `N16`–`N22`, `N24`, `N25` non-Metal, `N26` non-Metal — noting
`dx12 view.rs::shader_resource` was reviewed and left intact as a single
1-arm-per-dimension `match`) are done, as are Metal slices `N15`, `N25` mtl and
`N26` mtl; only the Metal slice `N23` remains open. The frame, the sizes and the
checks every area shares are in [file splits](file-splits.md).

The area is `crcbl-hal`, `crcbl-vk`, `crcbl-mtl`, `crcbl-dx12`, `crcbl-dcomp`
and the seam suite, `crates/crcbl/tests/hal_seam_e2e.rs`.

## What was read

- **In full, with comments removed:** the production code of the three
  `device.rs` files and of every file of 1,000 to 1,500 lines (the data of
  `capability.rs`'s table skipped).
- **By item list, with bodies read in part:** the other files past a limit. The
  `command.rs` files, the null backend and the `begin_render_pass` of each
  backend were read at their seams or their top-level statements only.
- **By item list only:** every test module.
- **Not looked at:** files of 1,000 lines or fewer, so none has a verdict on a
  second responsibility. Nothing in `crcbl-dcomp` is past a limit.

The survey counted `crcbl-mtl`'s `device.rs` wrong. A raw string in its test
module holds a `}` in the first column, so the module looked closed early. The
file is 3,400 production and 4,453 test lines, past both limits. `mesh_proof.rs`
was included into that test module, so it is test code. The frame's rows are
corrected.

## Verdicts

| File                                  | Production | Tests | Verdict (slice)                   |
| ------------------------------------- | ---------: | ----: | --------------------------------- |
| `crates/crcbl-dx12/src/device.rs`     |      5,220 | 9,961 | pre-split size; modules (N6, N22) |
| `crates/crcbl/tests/hal_seam_e2e.rs`  |          0 | 9,596 | by subject (N20)                  |
| `crates/crcbl-hal/src/null/tests.rs`  |          0 | 5,748 | pre-split size; by subject (N2)   |
| `crates/crcbl-vk/src/device.rs`       |      4,632 |   118 | pre-split size; modules (N4, N21) |
| `crates/crcbl-mtl/src/device.rs`      |      3,400 | 4,453 | pre-split size; modules (N8, N23) |
| `crates/crcbl-mtl/src/command.rs`     |      3,517 |   224 | pre-split size; cuts (N25)        |
| `crates/crcbl-hal/src/null.rs`        |      3,434 |     0 | pre-split size; modules (N1)      |
| `crates/crcbl-dx12/src/command.rs`    |      3,266 |    37 | modules (N10)                     |
| `crates/crcbl-vk/src/command.rs`      |      1,954 |    75 | modules (N9)                      |
| `crates/crcbl-hal/src/null/record.rs` |      1,725 |   332 | pre-split size; modules (N3)      |
| `crates/crcbl-hal/src/pipeline.rs`    |      1,546 |   662 | `bindings`, `state` (N18)         |
| `crates/crcbl-vk/src/pipeline.rs`     |      1,535 |    83 | `bindings`, `graphics` (N12)      |
| `crates/crcbl-mtl/src/binding.rs`     |      1,514 | 1,649 | pre-split size; cuts (N25)        |
| `crates/crcbl-vk/src/instance.rs`     |      1,457 |   431 | `surface.rs` (N16); a cut (N24)   |
| `crates/crcbl-hal/src/device.rs`      |      1,452 |   135 | leave                             |
| `crates/crcbl-mtl/src/swapchain.rs`   |      1,244 | 1,293 | pre-split size; modules (N15)     |
| `crates/crcbl-mtl/src/pipeline.rs`    |      1,291 |     0 | leave                             |
| `crates/crcbl-hal/src/capability.rs`  |      1,239 |   680 | `parity` (N19)                    |
| `crates/crcbl-dx12/src/pipeline.rs`   |      1,198 |   172 | leave                             |
| `crates/crcbl-dx12/src/binding.rs`    |      1,151 |   655 | `heap`, `plan`, `write` (N14)     |
| `crates/crcbl-dx12/src/instance.rs`   |      1,085 |   906 | `surface.rs` (N17)                |
| `crates/crcbl-dx12/src/adapter.rs`    |      1,068 |   664 | leave                             |
| `crates/crcbl-vk/src/adapter.rs`      |      1,067 |   967 | leave; a cut (N24)                |
| `crates/crcbl-dx12/src/debug.rs`      |      1,025 |   524 | leave                             |

Why each file is left:

- **hal `device.rs`:** the seam's two traits and what passes between them. A
  device is requested from an instance, and most of the file is their
  documentation.
- **mtl `pipeline.rs`:** making pipeline state. The reflection masks and the
  depth-stencil states are steps of it.
- **dx12 `pipeline.rs`:** the objects a pipeline is made from, root signature
  and state. The layout of a root signature is already planned in `root.rs`.
- **dx12 `adapter.rs`** and **vk `adapter.rs`:** describing an adapter, from the
  questions asked to the features and limits answered.
- **dx12 `debug.rs`:** what the device says went wrong. The removal diagnosis
  quotes the debug layer's messages.

Five files under the 1,500 line limit hold a second responsibility and are
split:

- **`capability.rs`:** the capability list, then the parity record, about 570
  lines from `DivergenceKind` to `parity_verdict`. It moves to
  `capability/parity` and is re-exported.
- **The three `surface.rs`:** each backend keeps the instance's surfaces in a
  file about something else. Each gains `surface.rs`.
  - From `crcbl-mtl`'s `swapchain.rs`, about 310 lines: `SurfaceKind`,
    `SurfaceEntry`, the surface capabilities and the `MetalInstance` surface
    verbs. The capability tests move too. The swapchain tests still read
    `MIN_LAYER_DRAWABLES` and `MAX_LAYER_DRAWABLES`, so those widen to
    `pub(crate)`.
  - From `crcbl-vk`'s `instance.rs`, about 600 lines: `SurfaceEntry`,
    `Surfaces`, the `InstanceInner` and `Instance` surface verbs, and the
    surface capabilities from `surface_composite_alpha` to `win32_refusal`.
  - From `crcbl-dx12`'s `instance.rs`, about 330 lines: `SurfaceEntry`,
    `SurfaceWindow`, `OFFSCREEN_HWND`, the surface verbs and `client_extent`.

  In `crcbl-vk` and `crcbl-dx12` the new module is a sibling of `instance.rs`,
  so the fields it reads, `surfaces` and the instance's `inner`, widen to
  `pub(crate)`. `instance.rs` re-exports what others call by its path.

  `Drop for InstanceInner` stays whole in vk `instance.rs`: surfaces, then the
  messenger, then the instance. It reads `Surfaces::live`, `Surfaces::zombies`
  and `SurfaceEntry::raw`, so those three widen to `pub(crate)`.

  In vk every inline test but
  `open_errors_survive_conversion_with_their_reason_intact` is about surfaces
  and moves. In dx12 the surface tests stay in `instance.rs`: they drive the
  `Instance` trait through the `tests` helpers that other modules also use.

- **`crcbl-dx12`'s `binding.rs`:** the shader-visible heaps, layout planning and
  group writes. They move to `binding/heap` (about 230), `plan` (300) and
  `write` (320), with the types in the root. `plan` is the name `crcbl-mtl`
  uses. `write` calls private items of the heaps, which widen to `pub(super)`.

## Modules

### The three `device.rs` files

A child module sees the private fields and items of its parent. So the types
stay in `device.rs`: the entry structs, `DeviceState`, `DeviceInner` and the
device handle. Only `impl` blocks and free functions move. No field moves, so
drop order cannot change.

`impl Device for …` cannot span modules. Each long body becomes a
`pub(super) fn …_impl` in its module, and the trait method keeps one line that
calls it, as `crcbl-vk` and `crcbl-mtl` already do for pipelines and bind
groups. A method that the root or a sibling calls gains `pub(super)`.

The `impl Device` of each native backend goes to `device/seam`, whole, with the
trait methods' docs, as `null/device` holds the null backend's. The types and
their tables are what stays in `device.rs`.

The three share names where they do the same job. All three columns are
measured, by `wc -l` after N4, N6 and N8.

| Module under `device/` | Holds                                                |    vk | dx12 | mtl |
| ---------------------- | ---------------------------------------------------- | ----: | ---: | --: |
| `open`                 | the constructor and its helpers                      |   445 |  292 | 117 |
| `support`              | `supports`                                           |   147 |  161 | 207 |
| `resources`            | buffers, images, views, samplers                     |   399 |  513 | 576 |
| `readback`             | `write_buffer`, the readback trio                    |   164 |  256 | 203 |
| `queries`              | query sets, results, statistics, `gpu_clock`         |   325 |  327 | 349 |
| `semaphores`           | semaphore verbs and waits                            |   177 |  192 | 297 |
| `submit`               | `submit`, `wait_idle`, encoder creation and drop     |   216 |  328 | 279 |
| `provoke`              | the validation self-test                             |   154 |      |     |
| `reclaim`              | what waits for the GPU before it is destroyed        |   329 |  181 |     |
| `swapchains`           | swapchain verbs, rings and backbuffers               | 1,048 |  615 |     |
| `teardown`             | `Drop for DeviceInner`, whole and in order           |   276 |   72 |  61 |
| `bindings`             | bind group layouts and groups                        |       |  270 |     |
| `pipelines`            | shaders, layouts, pipelines, the compile hook        |       |  270 |     |
| `refs`                 | what the encoder asks the device for while recording |       |  488 |     |
| `seam`                 | `impl Device`: the trait methods and their docs      |   394 |  914 | 734 |
| `tests`                | the test module                                      | stays |  out | out |

Where the three differ, and why:

- **`reclaim`.** Metal keeps an object alive while a command buffer holds it, so
  `crcbl-mtl` has nothing to queue. The name is not `retire`, which is already a
  module of `crcbl-dx12`. In `crcbl-vk` it takes `take_command_pool` and
  `keep_command_pool`.
- **`swapchains`.** `crcbl-mtl`'s verbs are already in its `swapchain.rs`. The
  row methods that file calls, such as `insert_drawable_rows`, stay in
  `device.rs`.
- **`bindings` and `pipelines`.** `crcbl-vk` and `crcbl-mtl` have these bodies
  in `pipeline.rs` and `binding.rs`; `create_sampler_impl` stays in vk
  `pipeline.rs`. `crcbl-dx12`'s cannot go to its two files of those names, which
  would pass the limit.
- **`refs`,** in `crcbl-dx12` only. `BufferRef`, `ImageRef`, `AttachmentRef` and
  the `Bound…` types stay in `device.rs` with the other types. Their `impl`,
  `mip_extent`, `subresource_index` and the `DeviceInner` lookups that build
  them move to `refs`.
- **`provoke`,** in `crcbl-vk` only: `provoke_validation_once`, both
  `provoke_validation` arms and `provocation_unavailable`.
- **`handle.rs`.** `crcbl-dx12`, `crcbl-vk` and `crcbl-mtl` have the tag, stamp
  and lookup functions in their own `handle.rs`. Each `device.rs` re-exports
  from it, so no caller changes.

The rest have these homes. In `crcbl-vk` the `DeviceInner` lookups, `queue_slot`
and `not_yet` stay in the root; `read_statistics` and `wait_for_query_set` go to
`queries`, `allocate` and `create_owned_image` to `resources`, `retire_from`,
`destroy_pipeline_handle`, `trash_raw`, `destroy_trash` and `retire_reading` to
`reclaim`, and `retire_swapchain`, `drain_pending_acquires`,
`forget_swapchain_rows` and `present_wait_ns` to `swapchains`. In `crcbl-dx12`:
`label_object`, `creation_error`, `heap_properties`, `resolve_count` and
`ZERO_SOURCE_BYTES` stay in the root, `zero_source` and `PCI_VENDOR_AMD` go to
`open`, `retained` to `bindings` and `open_list` to `submit`. `FIRST_NODE` stays
in the root too. Its `reclaim` holds the device fence (`signal`, `wait_for`,
`wait_fence_until`, `completed` and `poll_retire`), while each destroy that
parks is with its subject, and its `refs` takes `push_constants` and
`indirect_signature` with the lookups. In `crcbl-mtl` `to_ns`,
`MAX_SAMPLER_ANISOTROPY`, `pack_pipeline`, `build_pack_pipeline`,
`timestamp_noop`, `resolve_count`, `not_yet`, `unsupported`, `PACK_LABEL`,
`DeviceState`'s sweep and track, and the `Owner` and `Owned` traits and `owned!`
macro stay in the root.

Test subjects of `crcbl-dx12`, under `device/tests/`: `harness`,
`compute_probe`, `raster`, `copies`, `mesh`, `cluster`, `commands`, `resources`,
`caps`, `semaphores`, `swapchains`, `queries`, `compute`, `bindings` and
`refusals`. Of `crcbl-mtl`, under `device/tests/`: `harness`, `handles`,
`raster`, `pipelines`, `commands`, `submission`, `caps`, `resources`,
`refusals`, `indirect_commands`, and the native mesh proof. The helpers other
modules use live in `device/tests/harness.rs`, among them `open_device`,
`drain`, `readback_buffer`, `fill_mapped` and `POISON`; `device/tests.rs`
re-exports `open_device` and `fill_mapped` at `crate::device::tests::` for the
crate's other tests.

`mesh_proof.rs` moves beside those tests as a real module, `native_mesh_proof`,
and the `include!` goes. The path of its tests keeps the segment that
`run-mtl-mesh-e2e.sh` filters on.

### The null backend

`null/mod.rs` becomes `null.rs` first, a `git mv` alone. `NullDevice`,
`NullEncoder` and their private fields stay in `null.rs`, because
`request_device` and `create_command_encoder` build them by literal. Then:

- `null/instance` (about 380 lines): `NullInstance`, `NullPendingDevice`.
- `null/device` (about 370): `NullDevice`'s checks and the delegations.
- `null/device/…`: the bodies of `impl Device for NullDevice` under the names
  above, `support`, `resources`, `readback`, `bindings`, `pipelines`, `queries`,
  `semaphores`, `submit` and `swapchains`. That `impl` and what follows it are
  about 1,740 lines, so one module cannot take them.
- `null/encoder` (about 750): `NullEncoder`'s methods and its `CommandEncoder`.
- `null/record/command`, `event` and `state` (about 240, 290 and 310), with
  `Recorder`, `PipelineRecord`, `StageRecord` and `ObjectKind` left in
  `record.rs` (about 890). `Event` and `ValidationError` go together. `State`,
  `Object` and `Detail` become `pub(in crate::null)`, since `pub(super)` would
  reach `record` only.

`null/tests.rs` splits by subject into `devices`, `resources`, `pipelines`,
`mesh`, `bindings`, `swapchain`, `recording`, `queries`, `semaphores`,
`ownership`, `readback` and `indirect`, and keeps the shared helpers.

### The encoders and the rest

`command.rs` uses the same names in all three backends: `barriers`, `bindings`,
`compute`, `copies`, `draws`, `queries` and `render`. The encoder struct, `new`,
`finish`, `fail` and the debug labels stay in the root. `impl CommandEncoder`
cannot span modules either, so it delegates as above. In `crcbl-dx12`,
`Transitions` moves to `barriers` with its field still private.

The `mtl` rows are measured after N11, N13 and N15, with the command row's two
test modules included; the other rows are estimates from item spans.

| File under `src/`  | New modules, about                                                                                         |
| ------------------ | ---------------------------------------------------------------------------------------------------------- |
| vk `command.rs`    | `queries` 350, `draws` 280, `render` 270, `bindings` 220, `barriers` 210, `copies` 180; compute (70) stays |
| dx12 `command.rs`  | `copies` 800, `queries` 500, `render` 450, `draws` 280, `barriers` 270, `bindings` 220, `compute` 180      |
| mtl `command.rs`   | `draws` 457, `replay` 719, `render` 479, `copies` 450, `queries` 491, `compute` 243, `bindings` 268        |
| hal `pipeline.rs`  | `bindings` 720, `state` 480; the handles and pipeline descriptors stay                                     |
| vk `pipeline.rs`   | `bindings`, `graphics`; shaders, layouts, compute and the hook stay                                        |
| mtl `binding.rs`   | `plan` (set and layout planning) 322, `apply` 386                                                          |
| mtl `swapchain.rs` | `surface` 316, `surface/caps_tests` 104                                                                    |

`crcbl-mtl` has no `barriers`, since Metal tracks hazards itself, and it alone
has `replay`: `RenderCommand`, `RenderReplay` and their application.

The `pub` items of the HAL's `pipeline` are re-exported from it, so no public
path changes.

### The seam suite

The root file stays, and mounts its children with `#[path]`, as the
[render splits](../rendering.md#what-the-deleted-file-splits-render-plan-left-behind-2026-12-26)
do for test roots: `harness`, `refusals`, `compute`, `raster`, `copies`,
`push_constants`, `bindings`, `semaphores` and `queries`.

`every_declared_capability_behaves_the_way_it_was_declared`,
`the_parity_report_matches_the_reviewed_divergence_list` and `exercise` stay in
the root. The `windows` job's Vulkan suite excludes the first by exact name,
which a module path would no longer match.

## Long functions

Over 100 code lines. A function moves whole first and is cut where it lands.

| Function                     | Lines | Cut at, or why not                                                                     |
| ---------------------------- | ----: | -------------------------------------------------------------------------------------- |
| vk `VkDevice::open`          |   302 | preflight checks, the extension list, the extension loaders, queues and timeline (N21) |
| vk `DeviceInner::drop`       |   186 | the leak report (N21)                                                                  |
| vk `build_swapchain`         |   159 | surface choices, image registration with its unwind (N21)                              |
| vk `build_offscreen_ring`    |   104 | creating the ring images (N21)                                                         |
| vk `submit`                  |   101 | resolving waits and signals (N21)                                                      |
| dx12 `create_image_view`     |   149 | allocating the descriptors, writing them (N22)                                         |
| dx12 `Dx12Device::open`      |   133 | queue and fence, the capability block (N22)                                            |
| dx12 `reconfigure_swapchain` |   121 | recreating the buffers (N22)                                                           |
| mtl `submit`                 |   125 | resolving waits and signals, named as `crcbl-dx12` names them (N23)                    |
| mtl `create_image`           |   110 | a `check_image`, as `crcbl-dx12`'s `validate` has (N23)                                |
| vk `VkInstance::open_with`   |   263 | loader and layers, extensions, the messenger, adapters (N24)                           |
| vk `describe`                |   193 | the extension probe, the property query, the feature query (N24)                       |

The two vk device functions stay over 100 lines in part, on purpose. `open`
builds a `pNext` chain that borrows local feature structs, so the chain stays in
one body. `drop` is a destruction order, and a reader checks it in one place.

Not read well enough to cut, so N25 reads each first: dx12 `begin_render_pass`
178, mtl `binding/apply.rs`'s `apply` 159, mtl `replay` 145, vk
`create_rendering_pipeline` 138, vk `begin_render_pass` 138, vk
`write_descriptors` 127, mtl `begin_render_pass` 127, vk
`create_bind_group_impl` 124, dx12 `mesh` 119, dx12 `shader_resource` 115, vk
`create_mesh_pipeline_impl` 114, vk `pipeline_barrier` 114, vk `storage_buffers`
110, dx12 `plan_region` 108 and `plan_copy` 107. A `match` with one arm per
command or resource kind may be left, with that reason.

Long test functions are not cut.

## Names

| Old                                                                 | New       | Kind              | Who sees it |
| ------------------------------------------------------------------- | --------- | ----------------- | ----------- |
| `DISPATCH_ARGUMENTS` (mtl `command/compute.rs`)                     | `…_BYTES` | private constant  | nobody      |
| `PSV_RUNTIME_INFO_2`, `BIND_INFO_0`, `BIND_INFO_1` (dx12 `dxil.rs`) | `…_BYTES` | private constants | nobody      |
| `BITCODE_HEADER` (dx12 `bitcode.rs`)                                | `…_BYTES` | private constant  | nobody      |
| `SIZE`, `OVERRUN` (vk `provoke_validation`)                         | `…_BYTES` | local constants   | nobody      |

No user-visible name changes. No environment variable or public `get_` function
here breaks a rule.

## Rust idiom

- **Lint attributes.** The area's `#[allow]`s give no `reason`. Most silence
  `clippy::cast_*` lints, which the workspace does not enable, so they silence
  nothing: delete them. Making them `#[expect]` would fail the lint gate as
  unfulfilled. The two `large_enum_variant` ones become `#[expect]` with a
  reason. The `unused_mut` in vk `retire_swapchain` depends on a `cfg`, so it
  keeps `#[allow]` and gains a reason (N26).
- **No `.unwrap()`** was found in production lines.
- **Duplicates across backends** (`resolve_count`, `next_owner_id`, the handle
  tag functions) are not part of these slices. The backlog holds them.

## Slices, in build order

Each slice is one coder and one review. A move and a cut are separate commits. A
split makes one commit per new module, driven by item names, stopping at an item
it does not know.

**Moves.** The null backend goes first: it compiles and runs everywhere, and it
settles the module names. The seam suite goes last, so that it does not change
while it proves the backends. The D3D12 slices land before that backend's next
defect fix, ahead of the Vulkan ones if a fix is waiting.

1. **N1: `null/mod.rs`** to `null.rs`, then its modules. _(done)_
2. **N2: `null/tests.rs`** by subject. _(done)_
3. **N3: `null/record.rs`.** _(done)_
4. **N4: vk `device.rs`:** `handle.rs`, then the modules. _(done)_
5. **N5: dx12 `device.rs` tests** out, then by subject. _(done)_
6. **N6: dx12 `device.rs`** modules. _(done)_
7. **N7: mtl `device.rs` tests** out with `mesh_proof.rs`, then by subject.
   After the move, in a commit of its own,
   `native_mesh_pipelines_are_refused_where_the_stages_were_not_granted` asserts
   that its device is of the Metal 3 family: on any other, `check_mesh_support`
   refuses first and the test passes without reaching the grant. _(done)_
8. **N8: mtl `device.rs`** modules: `handle.rs`, then the rest. _(done)_
9. **N9: vk `command.rs`.** _(done)_
10. **N10: dx12 `command.rs`.** `Transitions`' field stays private in
    `barriers`. _(done)_
11. **N11: mtl `command.rs`,** its two test modules with `replay` and `queries`.
    _(done)_
12. **N12: vk `pipeline.rs`.** _(done)_
13. **N13: mtl `binding.rs`.** _(done)_
14. **N14: dx12 `binding.rs`.** _(done)_
15. **N15: mtl `swapchain.rs`:** its surfaces. _(done)_
16. **N16: vk `instance.rs`:** its surfaces. _(done)_
17. **N17: dx12 `instance.rs`:** its surfaces. _(done)_
18. **N18: hal `pipeline.rs`,** after the WebGPU splits' W1. The new files join
    the lists `js_mirror.rs` reads, with W1's directory test for them. _(done)_
19. **N19: hal `capability.rs`.** _(done)_
20. **N20: `hal_seam_e2e.rs`.** _(done)_

**Cuts,** after their file's move. What each must hold:

21. **N21: vk device functions.** `submit` keeps one state guard from the first
    lookup to `poll_retire`, so its helpers take the state and never lock.
    `build_swapchain` keeps the registration and its unwind under one guard.
    `open` keeps the `pNext` chain in one body, and `drop` its order. _(done)_
22. **N22: dx12 device functions.** `reconfigure_swapchain` makes every refusal
    before the wait and the first destroy, so that a refused call leaves the
    swapchain as it was. Then it waits for idle, destroys the views and images,
    clears the rows, resizes and registers, in that order, and holds no guard
    across the destroy or register calls: `create_image_view` locks the state
    itself. `create_image_view` keeps one guard and frees what it allocated when
    an allocation fails. _(done)_
23. **N23: mtl device functions.** `submit` keeps one guard: wait buffer, then
    commands, then signals, all committed before any is tracked. `create_image`
    keeps the order of its refusals, all before the texture is made. _(open —
    Metal)_
24. **N24: vk `open_with` and `describe`.** _(done)_
25. **N25: the unread functions,** one file per slice and a commit per function:
    vk `command.rs`, `pipeline.rs` and `spirv.rs` _(done)_; dx12 `command.rs`,
    `pipeline.rs` and `view.rs` (`dx12 view.rs::shader_resource` was reviewed
    and left intact as a single 1-arm-per-dimension `match`) _(done)_; mtl
    `command.rs` and `binding/apply.rs` _(done)_. `begin_render_pass` is cut
    into colour- and depth/stencil-attachment helpers; `replay` is a single
    exhaustive 1-arm-per-`RenderCommand` `match` and `binding/apply.rs::apply` a
    single exhaustive 4-arm `match` over `BoundResource`, both left intact like
    `dx12 view.rs::shader_resource`.

**Then.**

26. **N26: the byte constants,** a commit each, and the lint attributes.
    _(done)_

## Proof of each slice

A move is proven by the line comparison and the test names before and after, as
`AGENTS.md` says. The lines that may differ here include the delegations and the
new `_impl` signatures, so the script lists them for the reviewer and does not
skip them. In this area as well:

- The `// SAFETY` comments and the `unsafe` tokens of each crate count the same
  before and after. A comment stays on its block.
- Every `#[cfg(…)]`, `#[deny(…)]` and doc comment travels with its item.
  `supports` carries a `deny` for wildcard match arms.
- A Linux run compiles none of the code behind the macOS or Windows `cfg`, which
  holds every Metal and D3D12 file split here; only the modules gated
  `any(target_os, test)` compile. So compare the `#[test]` names in the source,
  and the test counts of the CI jobs below against the same jobs on `main`.
- Run `cargo nextest`, not `cargo test`, for `crcbl-vk`'s unit tests: the
  backlog records a deadlock in one process.

| Slices                                       | CI jobs                                                                                      | Device they run on                                |
| -------------------------------------------- | -------------------------------------------------------------------------------------------- | ------------------------------------------------- |
| N1 to N3, N18, N19                           | `linux`, `wasm32`                                                                            | none needed                                       |
| N4, N21                                      | `linux`, `windows`, `vk-e2e`, `display-e2e`                                                  | lavapipe; the last two present to a real window   |
| N16                                          | those of N4, and `display-e2e`, the one job that reaches the Wayland arm of `create_surface` | lavapipe, and a Wayland surface under nested sway |
| N9, N12, N24, N25's vk files                 | `linux`, `vk-e2e`, `windows`                                                                 | lavapipe                                          |
| N5, N6, N10, N14, N17, N22, N25's dx12 files | `linux` (cross-lint and docs, compile only), `windows`                                       | WARP only                                         |
| N7, N8, N11, N13, N15, N23, N25's mtl files  | `linux` (cross-lint without features, and docs), `macos`, `mtl-e2e`                          | Apple's paravirtual device                        |
| N20                                          | `vk-e2e`, `windows`, `mtl-e2e`                                                               | as above                                          |
| N26                                          | the rows of the backends each commit touches                                                 |                                                   |

N4 also runs `cargo check --release -p crcbl-vk`. The release arm of
`provoke_validation` is compiled only by the `build` job, which skips pull
requests.

What no CI job runs:

- **D3D12 on hardware.** WARP runs dispatches one after another. An RX 7900 XTX
  failed 158 tests that WARP passed before two fixes (2026-09-22), 157 of them
  for a missing barrier in the code N10 moves. N10, N22 and N25's dx12 files ask
  for a run of the GPU suites on a real adapter before they land
  ([what is unsettled there](../backlog/gpu-d3d12-hardware-gaps.md)); without
  one, the slice says hardware was not run.
- **Metal mesh shading.** CI's Mac has no Metal 3, so the mesh paths of N11, N13
  and N25's mtl files do not run, and neither does the native mesh proof that N7
  moves: `run-mtl-mesh-e2e.sh` needs a Metal 3 machine.
- **Metal counters.** That device reports `counterSets = 0`, so the timestamp
  and statistics code of N8 and N11 runs in no job. Nor does what the cut of mtl
  `begin_render_pass` in N25 touches: `pass_timestamps` and `attach_render`.

## What breaks silently

- **Comments and notes that name where a function lives.** Source comments in
  all four backends, `docs/backends.md` and the comments of
  `crates/crcbl-mtl/Cargo.toml` name functions and files of this area. The
  [grass](grass.md) plan cites hal `pipeline.rs` for fields that move to
  `pipeline/state`. The files stay, so `tools/check-doc-citations.sh` still
  passes. Each slice greps the names it moves.
- **Log targets** gain a segment. No script was found that filters on one of the
  moved targets; the harness scripts match message text.
  `tools/vk-validation-log-test.sh` has sample lines that keep the old target.
- **Feature-gated code** is compiled by neither cross-lint. The Metal e2e
  features are proven by `macos` alone.

A moved `include_str!`, a test file left out of a `mod` line or a missing row in
`js_mirror`'s lists fails loudly or shows in the name comparison. N1 and N7 also
edit the frame's table and this one, or the citation check fails on the old
paths.

## Order against other work

- The [android](android.md) plan edits `crcbl-vk`: split first.
- The `windows` 0.101 bump is [held back](../backlog/dependencies-held-back.md);
  whether `crcbl-dx12` needs code for it is unknown. If it does, it lands before
  the D3D12 slices or after them.

## Left alone, and decisions for the owner

Left alone: the files marked "leave", `crcbl-dcomp` and the other crates' shared
code.

1. **Split the Metal files now, while Metal is deferred?** Answered 2026-12-26:
   the owner said split them now, and gave them to the author of pull
   request 102. N7, N8, N11, N13, N15, N23, N25's mtl files and N26's Metal part
   go ahead with the rest of this plan; the [Metal plan](metal.md) holds the
   other Metal work.
