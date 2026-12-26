# Metal

**Status:** planned 2026-12-26, for a contributor who has a Mac. None of the
slices below is done. This is the one place for open work on `crcbl-mtl`.

The backend is built: it runs the engine's renderer offscreen, mesh and task
stages included. How it works, what was measured and why it is shaped as it is
are in the [backends notes](../backends.md) and in
[the hardware baseline](../metal-local-baseline.md),
[validation iteration](../metal-validation-iteration.md),
[geometry preference](../metal-geometry-preference.md) and
[material sampling](../metal-material-sampling.md) records.

## Deferred

The owner deferred Metal on 2026-08-21 ([backends notes](../backends.md), _Work
on both was deferred_): the crate and its CI jobs stay, and new implementation
stops, above all closing capability rows and writing features no runner can
execute. The reason was that no runner and no machine here could prove them.
Some Metal work has landed since, mesh and task stages among it. The
[profiler](profiler.md) plan says the same: Metal waits until the owner works on
a Mac.

Lifting the deferral is the owner's call (below). In code it means
`DEFERRED_BACKENDS` in `crates/crcbl-hal/src/capability.rs` stops naming
`BackendKind::Metal`, which
`every_parity_blocker_is_deferred_by_its_backend_or_by_its_capability` refuses
while a Metal row is neither closed nor deferred by its capability
(`PipelineStatisticsQuery` and `GpuClock`, slices C2 and C3).

The rules the backend was built under still hold
([backends notes](../backends.md), _Rules the plan set_): the renderer, ECS, UI
and editor do not change for a backend, a leak in the seam is fixed in the HAL
and re-verified on Vulkan, and API validation is on and gates. The exit bar
there (sandbox and editor run natively on macOS, frame times within about 15% of
Vulkan's on comparable hardware) has no recorded windowed run.

## What you need

### Hardware

Each slice names the least it needs.

- **Any:** no Mac. CI is the verdict.
- **Mac:** any Apple Silicon Mac.
- **Metal 3:** a GPU answering `supportsFamily:MTLGPUFamilyMetal3`, on macOS 13
  or later (`crcbl_mtl::quirk::check_mesh_support`). Mesh and task pipelines
  need it. The recorded proofs ran on an Apple M3 Pro, macOS 26.5.2.
- **Display:** a real window on a real screen, for presentation work.

The oldest macOS the binaries target is `MACOS_FLOOR` in
`crates/crcbl-mtl/src/adapter.rs`.

### Tools

- The Rust toolchain `rust-toolchain.toml` pins (rustup installs it on the first
  `cargo` call).
- cargo-nextest, at the version `.github/workflows/ci.yml` pins:
  `cargo install cargo-nextest --locked --version <that version>`.
- Xcode, for `xcrun metal`, `xcrun clang`, the frame debugger and Instruments.
  No version is pinned; write down the one you used with any result.
- A shader compiler is not needed to build: the MSL is committed. **Regenerating
  shaders is not supported on a Mac**:
  `crates/crcbl-shaders/tools/compile-shaders.sh` demands the pinned `slangc`
  and a pinned `dxc` whose download is a Linux one, even with `--check`. Edit
  the `.slang` source and regenerate on Linux.
- `run-metal-stage-link.sh` alone wants its own `slangc` and `rg` (slice H14).
- Chrome and Node, for the browser legs (W7).

### Variables

- `CRCBL_GPU=mtl` picks the backend. The agnostic suites refuse to run without a
  `CRCBL_GPU`.
- `CRCBL_ADAPTER` pins an adapter class (`integrated`, `discrete`), for an Intel
  Mac with two GPUs.
- `CRCBL_SEAM_WITHHOLD=all` runs the seam suite's refusal half.
- `CRCBL_MTL_VALIDATION` says whether `crcbl-mtl`'s tests require the debug
  layer.
- Apple's own, which must be set before the process starts: `MTL_DEBUG_LAYER=1`,
  `MTL_DEBUG_LAYER_ERROR_MODE` and `MTL_DEBUG_LAYER_WARNING_MODE` (`assert`,
  `nslog` or `ignore`), `MTL_SHADER_VALIDATION=1` and
  `MTL_SHADER_VALIDATION_{ENABLE_ERROR_REPORTING,REPORT_TO_STDERR,ABORT_ON_FAULT}=1`.
- Do not bless goldens on Metal. They are lavapipe's; a mismatch is a finding.

The strict set, for the suites that do not set it themselves:

```sh
export CRCBL_GPU=mtl MTL_DEBUG_LAYER=1 MTL_SHADER_VALIDATION=1
export MTL_DEBUG_LAYER_ERROR_MODE=assert MTL_DEBUG_LAYER_WARNING_MODE=assert
export MTL_SHADER_VALIDATION_ENABLE_ERROR_REPORTING=1
export MTL_SHADER_VALIDATION_REPORT_TO_STDERR=1
export MTL_SHADER_VALIDATION_ABORT_ON_FAULT=1
```

Turn validation off (`MTL_DEBUG_LAYER=0 MTL_SHADER_VALIDATION=0`) for any
timing.

### Running the suites

From the repository root. The `run-*-e2e.sh` scripts hand their arguments to
nextest, so `-E 'test(<name>)'` runs one test; `run-alcove-views.sh` and
`run-metal-stage-link.sh` ignore theirs.

| Command                                                                                                 | What it runs                                                               |
| ------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------- |
| `cargo nextest run --workspace --all-features`                                                          | host tests, the backend's pure ones included                               |
| `crates/crcbl-mtl/tests/run-mtl-e2e.sh`                                                                 | `crcbl-mtl`'s device tests; defaults validation on, logging with `nslog`   |
| `crates/crcbl-mtl/tests/run-mtl-mesh-e2e.sh`                                                            | native object and mesh proofs; strict; Metal 3                             |
| `crates/crcbl-shaders/tests/run-metal-stage-link.sh`                                                    | mesh to fragment stage link; Metal 3; fails with the pinned `slangc` (H14) |
| `crates/crcbl/tests/run-hal-seam-e2e.sh`                                                                | the seam suite; run again with `CRCBL_SEAM_WITHHOLD=all`                   |
| `crates/crcbl/tests/run-render-e2e.sh`, `run-forward-e2e.sh`, `run-mesh-e2e.sh` (in the same directory) | renderer goldens, the forward pass, the lit mesh                           |
| `crates/crcbl/tests/run-draw-gen-e2e.sh`, `run-sprite-e2e.sh`, `run-tiling-e2e.sh`, `run-gltf-e2e.sh`   | draw generation, sprites, tiling, an imported glTF                         |
| `apps/quarry/tests/run-quarry-e2e.sh`, `apps/alcove/tests/run-alcove-views.sh`                          | cluster LOD, ambient occlusion views; no CI job runs them on Metal         |
| `cargo nextest run -p crcbl-shell --test appkit_session --no-tests fail --success-output immediate`     | the AppKit backend; it takes over the desktop while it runs                |
| `cargo run --release -p sandbox -- --backend mtl`, and the same for `-p editor`                         | a window; add `--headless` for none                                        |

The `apps/*/tests/run-*-golden.sh` scripts take `CRCBL_GPU` too, against
lavapipe's goldens. Of those, only lantern's is recorded on Metal; it and the
quarry suite passed under strict validation on the M3 Pro
([material sampling](../metal-material-sampling.md)).

## What CI covers and what it cannot

| Job (`.github/workflows/ci.yml`) | Image        | Runs                                                                                           |
| -------------------------------- | ------------ | ---------------------------------------------------------------------------------------------- |
| `linux`                          | Linux        | type check and rustdoc for `aarch64-apple-darwin`; feature-gated tests are not compiled        |
| `macos`                          | macos-latest | clippy and workspace tests with all features, a default-feature build, `appkit_session`        |
| `mtl-hardware-e2e`               | macos-26     | `run-mtl-e2e.sh`, a detached-layer drawable test included                                      |
| `mtl-e2e`                        | macos-15     | `xcrun metal -c` over the committed MSL; render (strict), seam, draw-gen, sprite, tiling, glTF |
| `mtl-e2e-mesh`                   | macos-15     | the forward and lit mesh suites, strict ("mesh" is the lit mesh, not mesh shaders)             |
| `build`                          | macos-latest | an `aarch64-apple-darwin` release binary                                                       |

`.github/workflows/pages.yml`'s `render-harness` draws the browser's golden
scenes on macos-15 and compares them with a live Metal frame
(`web/run-cross-backend-e2e.sh --reference mtl`); its `probe-macos` is off (W7).
No job runs `run-mtl-mesh-e2e.sh`, `run-metal-stage-link.sh`, a sample's suite
on Metal or a windowed program.

Every Metal job runs on an `Apple Paravirtual device`
([backends notes](../backends.md), _MEASURED — CI's Metal device can serve
neither query_, and _Accepted: CI will not have a real Metal GPU_). It has no
Metal 3, so no mesh pipeline; it lists no counter set, so no timestamp or
statistics buffer; it proves nothing about a real driver. Why the jobs use two
images is in the [baseline](../metal-local-baseline.md) and in `ci.yml`'s
comments.

So a green `mtl-e2e-mesh` job (`mtl e2e forward + mesh`) does not check the task
stage. Five `mesh_e2e` tests print "no task stage on this device" there, return
early and count as passed:

- `the_chunked_task_stage_draws_what_one_workgroup_per_pair_draws`
- `the_chunked_task_stage_counts_every_pair_once`
- `the_task_extents_are_each_bucket_s_chunks`
- `a_two_mode_flat_frame_draws_what_one_workgroup_per_pair_draws`
- `the_flat_work_list_is_every_closed_region_s_chunks`

Those five check it only on a real Mac with Metal 3. On an M3 Pro with macOS 26
all 123 tests passed on 2026-12-26, as
[#102](https://github.com/kryptic-sh/crcbl/pull/102) reports.

## Slices, in build order

A slice is one coder and one review. Where a slice names a backlog item, the
facts are there.

### Phase 0: the baseline on a Mac

The last recorded hardware runs are from 2026-09-10 and 11, and the crate has
changed since.

- **B1: run every suite on current `main`** (Metal 3, or Mac with the mesh
  proofs marked not run). The table above, strict where the script allows.
  Record the machine, macOS, Xcode and Rust versions and each suite's summary
  line in a dated record beside [the baseline](../metal-local-baseline.md). A
  failure becomes a slice here. It also settles two things never run on Metal:
  the viewer's grid floor
  ([viewer leftovers](../backlog/viewer-slice-leftovers.md)) and the sparks
  effects' pixels ([sparks](../backlog/sparks-unbuilt-scope.md)) need a look by
  hand.
- **B2: open the programs** (Display). Sandbox and editor in a window: the first
  recorded run of the exit bar's first half. File what breaks
  ([platform coverage](../backlog/shell-platform-coverage.md)). Depends on B1.
- **B3: one Xcode frame capture** (Mac). Check that objects and debug groups are
  labelled ([seam coverage](../backlog/gpu-seam-coverage-gaps.md), _No RenderDoc
  capture_), and read a read-only depth pass's store action, which no device has
  been seen to apply (`conv::depth_store_action`).
- **B4: list the counter sets** (Mac).
  `a_device_reports_its_counter_sampling_gpu_families_and_timestamp_correlation`,
  in `run-mtl-e2e.sh`, prints them. Whether any Apple Silicon Mac lists
  `MTLCommonCounterSetStatistic` is unconfirmed, and it decides C3.

### Phase 1: the file splits

The [native GPU splits](file-splits-native-gpu.md)' Metal slices: **N7, N8, N11,
N13, N15**, then **N23**, the Metal files of **N25** and the Metal part of
**N26**. The owner said on 2026-12-26 to split them now. They need no Mac (CI
proves them), and they land before new code in those files, so that nothing is
written twice.

CI cannot run the mesh paths of N11, N13 and N25, nor the native mesh proof that
N7 moves. With a Metal 3 Mac, run `run-mtl-mesh-e2e.sh` on each of those (slice
G1), before it lands where possible.

### Phase 2: hardening

All are proved by CI unless said otherwise.

- **H1: fail every CI step on an API misuse** (Any). Only the render, forward
  and mesh steps do. The seam, draw-generation, sprite, tiling and glTF steps
  run the debug layer on `nslog` without shader validation, the withheld-seam
  step sets no `MTL_*` variable, and `run-mtl-e2e.sh` defaults to `nslog` with
  shader validation. Move them all to `assert`. Some of `run-mtl-e2e.sh`'s
  probes end empty encoders on purpose and must change first. It may surface
  real findings.
- **H2: prove the gate can fail** (Any; needs a design, as a violation aborts
  the process). No deliberate violation exists, so the fault half of the
  teardown guard is exercised by nothing. The load and store action validations
  are off, and shader validation is asked for and reported, never asserted.
  After H1.
- **H3: fail on objects alive at teardown** (Any). `run-mtl-e2e.sh` only warns;
  the Vulkan and browser runners fail
  ([CI gaps](../backlog/ci-gaps-cron-apt-scripts.md)).
- **H5: show a GPU-side wait orders two submissions** (Any; the paravirtual
  device may not be able to). The one test shows that a wait does not wedge the
  queue and that a host signal opens it. After N8.
- **H6: test the deferred render list's replay order off macOS** (Any). Only the
  copy it takes of push-constant bytes is held (by the seam suite's
  `exercise_push_constants_on_graphics`). With or after N11, which gives
  `replay` its own module.
- **H7: hold the seam's image rules** (Any). Owed once the deferral is lifted,
  as H12 is: the [backends notes](../backends.md) keep it as a record until
  then. `create_image` takes `mip_levels == 0` as one, refuses no mip count past
  the full chain and accepts a multisampled image that is not 2D; its sampler
  floor lets NaN anisotropy through; view counts are clamped where the seam
  refuses them. Details in
  [seam coverage](../backlog/gpu-seam-coverage-gaps.md). After N8 and N23.
- **H8: a failed command buffer must not finish a timeline value** (Any: a
  deliberately failed buffer may work on CI's device). `SemaphoreEntry::reached`
  counts it as finished, so `poll_readback` with `after` and `wait_semaphores`
  could answer over unwritten memory
  ([lost devices](../backlog/gpu-lost-device-gaps.md)). After N8.
- **H9: test the depth-bias widening** (Any). The seam's `i32` is widened to
  Metal's `f32` with no test (`raster_state` in
  `crates/crcbl-mtl/src/pipeline.rs`).
- **H10: check the pure and device test split** (Any).
  [Test hygiene](../backlog/tooling-test-hygiene.md).
- **H11: stale comments** (Any).
  - `crates/crcbl-mtl/src/lib.rs`, _What is still refused_, names query sets and
    indirect-count draws as refused; both are built, and the same file says
    indirect count is on.
  - Comments in `crcbl-render`, `crcbl-shaders` and the seam suite say
    `crcbl-mtl` withdraws `DESCRIPTOR_INDEXING`; it reports it on macOS 13 and
    later. Grep `withdraws`; `mesh.slang` waits for a shader rebuild.
  - `crates/crcbl-mtl/Cargo.toml`'s `mtl-e2e` comment and `binding.rs`'s on
    bindless writes are listed in
    [stale comments](../backlog/stale-source-comments.md).
- **H12: refuse a writable storage binding of host memory** (Any). Owed once the
  deferral is lifted (decision 1); until then the
  [backends notes](../backends.md) keep it as a record. The seam requires
  `MemoryLocation::DeviceLocal` for a buffer a shader writes
  (`BufferDesc::memory`), and the null, Vulkan, D3D12 and WebGPU backends
  enforce it. The buffer arm of `binding.rs`'s bind-group builder does not, so
  the mistake shows only on D3D12 (_`crcbl-mtl` still takes a writable storage
  binding of host memory_). Test it as
  `a_writable_storage_binding_refuses_host_visible_memory` does on Vulkan. After
  N13.
- **H13: gate `BUFFER_DEVICE_ADDRESS` on the right question** (Any). Only when
  something on Metal needs `BufferUsage::DEVICE_ADDRESS` (ray tracing would); it
  is left alone deliberately until then, as `features_of`'s doc comment and the
  [backends notes](../backends.md) say. `adapter::features_of` reports it from
  `supportsFamily(MTLGPUFamily::Metal3)`, but CI's device answers false and
  returns usable `gpuAddress` values. `gpu_address_is_available` (a macOS
  version check) is what `DESCRIPTOR_INDEXING` uses. No test creates a buffer
  with that usage on Metal, so add one with the fix.
- **H14: repair or delete `run-metal-stage-link.sh`** (Any to change, Metal 3 to
  run). It demands `slangc` 2026.14 while the pin has moved on, and nothing runs
  it. Owner's call below.

### Phase 3: mesh shading (Metal 3)

- **G1: run the native mesh proofs and `run-mesh-e2e.sh`** and record the
  result. Repeat after each [native GPU splits](file-splits-native-gpu.md) slice
  that touches a mesh path.
- **G2: the flat task dispatch on Metal.** MSL's object function copies the
  whole payload from every thread, and the design has run on no Metal device
  ([indirect draws](../backlog/rendering-indirect-draw-leftovers.md)). After G1.
- **G3: the mesh-stage base override's sabotage**, proven red only on Vulkan
  ([skinning prepass](../backlog/skinning-prepass-gaps.md)). After G1.
- **G4: do the shared positions differ on Metal?** (Mac for the depth half,
  Metal 3 for the mesh half.) On a real device, compare what the vertex and mesh
  stages compute, and the depth pass's positions against the forward pass's.
  This is the Metal part of
  [position invariance](../backlog/rendering-position-invariance.md).
- **G5 (optional): mask a mesh pipeline's bindings.** It binds with
  `BindingMask::all()`, since `crcbl_mtl::binding` has no object or mesh mask.
  Why the debug layer once named buffers 3, 4 and 5 and not 1 and 2 is also
  unread (`MTLBinding::isUsed`; [backends notes](../backends.md), _Metal binds
  by reflection_).

Metal still prefers `IndirectPerBatch`; revisit only if a scene favours mesh
([geometry preference](../metal-geometry-preference.md)).

### Phase 4: windows and presentation (Display)

- **W1: read the bytes off a presented drawable.** No test reads the sRGB
  encoding there: the drawable test checks the layer's configuration. D3D12's
  `a_windowed_swapchain_presents_paces_and_resizes_on_a_real_hwnd` is the
  template. After N15.
- **W2: what the window server does with a `PreMultiplied` layer.** No test
  reads the screen (not checked since 2026-10-17;
  [transparency](../backlog/shell-frame-pacing-region-transparency.md)).
- **W3: presentation timing.** `MTLDrawable::presentedTime` was 0 for all of
  five presents on a layer never on screen, so measuring needs a window on a
  real display. `attach_presented_handler` in `swapchain.rs` would read
  `presentedTime` (an `objc2-metal` feature, `objc2-core-foundation`, not a new
  dependency), and the HAL needs a method to return it. Nothing wants one while
  every run is offscreen. After N15.
- **W4: pace a frame loop against a layer.** No test drives `crcbl`'s
  `FramePacer` against the detached layer CI's swapchain tests use, though it
  can supply a presented sequence: that needs a frame loop over acquire, present
  and wait with a real clock. Its verdict against a real screen follows W3.
- **W5: variable refresh.** `Device::display_timing` answers `Unknown` by
  construction, and ProMotion is untried
  ([present coverage](../backlog/gpu-windowed-present-coverage.md)). Needs a
  ProMotion or VRR panel; with W3.
- **W6: the display's adapter.** `Instance::display_adapter` is `None` on macOS
  ([adapter choice](../backlog/adapter-choice-gaps.md)). Matters only to an
  Intel Mac with two GPUs.
- **W7: quarry on a Mac's browser.** WebGPU over Metal, not `crcbl-mtl`:
  quarry's loop stops after the canvas is blurred, and `probe-macos` is off for
  it ([quarry on a Mac](../backlog/web-quarry-stops-drawing-on-mac.md)).

### Phase 5: performance (Mac; after phase 1)

Measure with validation off, alternating the two builds, on an otherwise idle
machine, as the [baseline](../metal-local-baseline.md) does. Work on the frame
path otherwise follows [the parked rule](../backlog/perf-review-parked.md).

- **T1: the bind path.** An M3 Pro profile of headless lantern at 720p
  (2026-09-11) showed about 1.16 ms of GPU a frame against 3.9 to 6.9 ms of
  wall, with `malloc` 33% of samples; the hottest `crcbl-mtl` code was
  `close_open` and `binding::apply`. `BindCache` is made anew per encoder and
  `entry` grows each table on first use, so every encoder allocates again. Size
  the tables from the pipeline layout (`plan_layout` bounds it) or keep them
  across encoders. Nothing was changed. The per-bind vectors and `bytes_changed`
  allocation in
  [backend candidates](../backlog/perf-candidates-backends-browser.md) are the
  same area. After N11 and N13.
- **T2: start-up pipelines.** MSL compiles per shader module, at an unrecorded
  cost, and the parallel build's jobs run without an autorelease pool
  ([start-up pipelines](../backlog/rendering-startup-pipelines.md)). The pool
  needs no Mac; the timing does.
- **T3: the exposure histogram's threadgroup arrays** on Apple GPUs
  ([unmeasured](../backlog/perf-port-unmeasured.md)). Needs the Metal debugger.

### Phase 6: counters and the profiler

- **C1: the "implemented but unproven here" row state** (Any). Decided
  2026-09-25 and not built
  ([parity blockers](../backlog/gpu-parity-blockers.md)).
- **C2: the GPU clock** (Mac). Bind `sampleTimestamps:gpuTimestamp:` for
  `Device::gpu_clock` and convert the GPU's counter units to nanoseconds;
  `adapter::sample_correlation` already makes the call. Closes `GpuClock`.
- **C3: pipeline statistics** (Mac listing the statistic set, B4). The sample
  buffer and resolve exist; nothing samples one (`PassStatisticsWrites` is
  refused) or reads one (`Device::pipeline_statistics` refuses, and
  `query_results` refuses the kind). `DIVERGENCES`' Metal
  `PipelineStatisticsQuery` row says what retiring it takes. This is the
  [profiler](profiler.md)'s P1 on Metal.
- **C4: hardware counters** (Mac, Xcode). `MTLCounterSet` per pass: the
  [profiler](profiler.md)'s P5, with its capture tracks
  ([capture gaps](../backlog/tooling-profile-capture-gaps.md)). Metal has no
  driver query for compiled pipeline statistics, which the
  [profiler](profiler.md)'s P6 records as a divergence.

`OcclusionQuery` is parked on every backend, waiting on a begin and end verb on
the seam, not on Metal work
([parity blockers](../backlog/gpu-parity-blockers.md)).

### Phase 7: features

None is designed for Metal, and several wait on a decision shared with every
backend.

- **Seam decisions with Metal arms**: usage refusals, `format_features`,
  `render_area` and clears, non-exclusive acquire
  ([decided and unbuilt](../backlog/gpu-seam-decided-checks.md)), and rewriting
  a bind group while recording or without `UPDATE_AFTER_BIND`, which the seam
  has to settle first ([seam coverage](../backlog/gpu-seam-coverage-gaps.md)).
  Each lands with its Vulkan slice.
- **HDR output** through `CAMetalLayer` EDR
  ([HDR](../backlog/rendering-hdr-display-output.md)); needs an HDR display.
- **Ray tracing**: Slang cannot emit ray queries for Metal yet
  ([ray tracing](../backlog/rendering-ray-tracing.md),
  [traced probes](../backlog/rendering-probe-traced-updater.md)). Re-check at
  each Slang pin bump.
- **A packaged app bundle** will need `LSMinimumSystemVersion` (`MACOS_FLOOR`);
  the engine packages none yet.
- **Sharing helpers** the backends duplicate
  ([list](../backlog/gpu-backend-duplicated-helpers.md)), after phase 1.
- **The Vulkan suballocator's shape** applies here too: one allocation per
  resource ([suballocator](../backlog/gpu-vulkan-suballocator.md)).

## Decisions for the owner

1. **Lift the deferral?** Options: lift it for a contributor with a Mac, so the
   counter and presentation work can start; or keep it and take only phases 0 to
   3, which prove and harden what exists. Lifting means new features on a
   backend CI mostly cannot run, so each needs a hardware run on record. It also
   decides whether that contributor's Mac counts as the Mac the
   [profiler](profiler.md) plan waits for.
2. **`run-metal-stage-link.sh`:** move its `slangc` pin to the shaders' pin and
   run it by hand with the mesh proofs, wire it into a job (none has Metal 3),
   or delete it. The mesh proofs already link and draw; it links freshly
   compiled and committed MSL without the engine.

Settled, not to reopen: no Vulkan or MoltenVK and no OpenGL on Apple, no
indirect command buffers for indirect count, no gate on the paravirtual device's
name ([backends notes](../backends.md)).

## Adjacent, out of scope here

macOS work that is not the GPU backend stays in the backlog:

- [platform scope: iOS, AppKit input region and pacing, F11](../backlog/platform-scope-calls.md)
- [AppKit paths no run has exercised](../backlog/shell-appkit-unverified.md)
- [input methods](../backlog/shell-input-method-gaps.md),
  [panels and popups](../backlog/shell-panels-popups-gaps.md),
  [desktop integration](../backlog/shell-desktop-integration.md),
  [real gamepads](../backlog/input-gamepad-gaps.md),
  [accessibility](../backlog/ui-accessibility-gaps.md)
- [CoreAudio](../backlog/mixer-macos-and-unverified.md),
  [system fonts](../backlog/font-lookup-and-mapping.md),
  [notifications](../backlog/notify-create-and-other-platforms.md),
  [Steam on macOS](../backlog/steam-server-and-shipping.md)
