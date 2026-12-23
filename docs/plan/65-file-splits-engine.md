# 65 — Files into modules: Engine

**Status:** planned 2026-12-23, on the owner's request. Nothing is done. The
frame, the sizes and the checks every area shares are in
[62-file-splits.md](62-file-splits.md).

The area is `crcbl`, `crcbl-app`, `crcbl-cli`, `crcbl-server` and
`crcbl-client`. Almost all of it is moves. Every public path stays where it is,
so no app and no example changes for a move. The risk is in `engine.rs`: its
macros are only type checked where an app invokes them.

## What was read

- Read in full, with comments removed: the production code of `engine.rs`,
  `screenshot.rs` and `present.rs`.
- Read by item list, with bodies only where a seam runs: `args.rs` of
  `crcbl-cli` and the parser test in `docgen.rs`, `scene_edit.rs`, `host.rs`,
  `lib.rs` of `crcbl-client`, `debug_console.rs`, `web.rs`, `registry.rs` and
  `lib.rs` of `crcbl-server`. The long functions named below were read too;
  `open`, `fmt` and the parsers only by their structure.
- Read by item list only: `present/tests.rs`, `cli.rs`, the other inline test
  modules, `lan.rs`, `peer.rs`, `engine_video.rs`, `args.rs` of `crcbl`,
  `settings_cmd.rs`, `backend.rs`, `bench/phys.rs` and `lod_cmd.rs`. A slice
  reads its file whole first, and reports a seam that does not hold.
- Not read: the bodies in `screenshot/build.rs`, `meadow.rs`,
  `scene_physics.rs`, `rebind.rs`, `replay_record.rs` and the files under 600
  production lines. A second responsibility in one of them is not ruled out.

## The files

Sizes are production and test lines, from the frame's survey.

| File                                        | Sizes         | Verdict                                                    |
| ------------------------------------------- | ------------- | ---------------------------------------------------------- |
| `crates/crcbl/src/engine.rs`                | 8,048 / 9,057 | tests out and split, then modules (below)                  |
| `crates/crcbl/src/screenshot.rs`            | 7,862 / 1,033 | tests out, then modules (below)                            |
| `crates/crcbl-app/src/present.rs`           | 2,830 / 0     | `open`, `adapter_walk`, `pacing`, `frame`                  |
| `crates/crcbl-app/src/present/tests.rs`     | 0 / 3,062     | by subject (below)                                         |
| `crates/crcbl-cli/src/args.rs`              | 2,641 / 1,299 | tests out, then a module per command                       |
| `crates/crcbl-cli/tests/cli.rs`             | 0 / 3,056     | `crpix`, `lod`, `bench`, `sim`, `settings`                 |
| `crates/crcbl/src/scene_edit.rs`            | 2,022 / 0     | `error`, `picking`, `editing`, `perform`, `loading`        |
| `crates/crcbl-server/src/host.rs`           | 1,725 / 0     | `admission`, `messages`, `counters`                        |
| `crates/crcbl-client/src/lib.rs`            | 1,438 / 1,476 | tests out, `handshake`, `interpolation`, `send`, `recv`    |
| `crates/crcbl/src/debug_console.rs`         | 1,224 / 175   | `commands`: the engine's own commands and `EngineLink`     |
| `crates/crcbl/src/web.rs`                   | 1,187 / 635   | `logger`, `exports`                                        |
| `crates/crcbl/src/registry.rs`              | 1,177 / 0     | leave: one job, and under 1,500                            |
| `crates/crcbl-server/src/lib.rs`            | 612 / 1,633   | tests out only                                             |
| `crates/crcbl-server/src/peer.rs`           | 951 / 0       | leave: one peer's session                                  |
| `crates/crcbl/src/lan.rs`                   | 949 / 0       | leave: under the limit; `LanClient` goes first if it grows |
| `crates/crcbl/src/settings/engine_video.rs` | 904 / 904     | leave: one settings section                                |
| `crates/crcbl/src/args.rs`                  | 893 / 878     | leave: the flags every sample has                          |
| `crates/crcbl-cli/src/settings_cmd.rs`      | 815 / 421     | leave: one command                                         |
| `crates/crcbl-app/src/backend.rs`           | 777 / 779     | leave: one choice of backend                               |
| `crates/crcbl-cli/src/bench/phys.rs`        | 773 / 503     | leave: one scenario                                        |
| `crates/crcbl-cli/src/lod_cmd.rs`           | 746 / 42      | leave: one command                                         |

## `engine.rs`

`engine.rs` keeps `Loop`, its `new`, `finish`, accessors and `GameLoop` impl,
the frame constants, `VIDEO_NOT_IN_FORCE` and a `pub use` for every item that is
public today. `Loop`'s fields are private and stay so: a child module can reach
them. The modules that exist under `engine/` stay.

| New module            | Holds                                                                                                                                   | About lines |
| --------------------- | --------------------------------------------------------------------------------------------------------------------------------------- | ----------: |
| `error`               | `GpuError`, `LoopError`, their impls                                                                                                    |         220 |
| `context`             | `GpuContext`, `PendingGpuContext`, `GpuContextDesc`, `GpuOptions`                                                                       |         900 |
| `context/capture`     | `ScreenshotRequest`, `PendingScreenshot`, `set_screenshot`, `begin_screenshot`, `finish_screenshot`                                     |         180 |
| `settings_source`     | `SettingsSource`                                                                                                                        |         220 |
| `paths`               | `ForcedPaths`, `DevicePathRows`                                                                                                         |         140 |
| `clock`               | `FrameLimit`, `FramePacer`, `sleep`, `spin_until` and their constants, `RealClock`, `Clock`                                             |         560 |
| `events`              | `Pending`, `TouchContact`, `Handled`, the engine's reserved keys, `fresh_press`, `reserved_key_use`, `game_captures`, `toggles_console` |         440 |
| `pointer`             | `PointerCapture`, `PointerUpdate`, `TouchUpdate`, the coordinate helpers; `route_contact_to_menu`, `point_contact`                      |         340 |
| `game_loop`           | `GameLoop`, `drive`, `Flow`, `ExitReason`, `FrameBudget`, `lose_focus`, `run_ticks`, `heartbeat_due`                                    |         260 |
| `window`              | `ModeRequest`, `can_honour`, `open_window`, `open_shell`, `DEFAULT_WINDOW_SIZE`, `requested_window_size`, `accept_close`                |         270 |
| `menu_pump`           | `MenuAction` and its ids, `MenuPump`, `steer`                                                                                           |         370 |
| `boot`                | `PolledGpu`, `BootStage`, `Booted`, `PolledBoot`, `arm_screenshot`, `impl_polled_gpu`, `impl_pending_loop`                              |         520 |
| `bundle`              | `GpuSurface`, `GameGpu`, `HoldsContext`, `impl_game_gpu`, `__impl_game_gpu`, `impl_polled_bundle`                                       |         500 |
| `hosted`              | `HostedGame`, `FrameInfo`, `RunSummary`, `LoopConfig`                                                                                   |         830 |
| `frame`               | `Loop`: `frame`, `frame_held`, `held_idle`, `frame_body`, the cursor reconciles, `record_frame_cost`, `draw_debug_overlay`              |       1,000 |
| `requests`            | `Loop`: every `drain_*`, `write_profile`, `apply_debug_view`                                                                            |         170 |
| `menu.rs` (exists)    | gains `Loop`'s `apply`, `toggle_display_mode`, `draw_menu`                                                                              |             |
| `confirm.rs` (exists) | gains `Loop`'s `propose`, `answer_prompt`, `tick_confirm`, `resolve_confirm`                                                            |             |

What the move has to get right:

- **Visibility.** `pub(super)` for `Loop`'s private methods that move, for
  `MenuPump::over_prompt`, for `PendingGpuContext`'s fields and `block` (a test
  helper builds one), for `ModeRequest::honoured` (tests read it), for `video()`
  and `pacing()` of `SettingsSource`, for `FrameBudget::reconfigures_in_a_row`
  (`tests/frame_gate.rs` reads it), for `begin_screenshot` and
  `finish_screenshot` (`context` calls them), and for the free helpers above
  that another module or a test calls.
- **Shared items.** `surface_pixels` moves to `pointer`, and `console_button.rs`
  and `pause.rs` import it from the parent, so `engine.rs` imports it back.
  `menu.rs` takes the menu ids and the menu keys from the parent the same way.
  The frame constants stay in `engine.rs`, since `error`, `clock`, `context` and
  `game_loop` read them.
- **Macros.** The paths inside them are `$crate::engine::…`, which the
  re-exports keep. A missing one shows only in a crate that invokes the macro.
- **The trace spans** keep their order and depth;
  `a_traced_frame_records_the_loops_phases_in_order_and_at_their_depths` holds
  them.

**Tests.** The inline module moves to `engine/tests.rs`, then splits past 3,000
lines into a `harness` (`FakeGpu`, `FakeGame` and the helpers the existing
children take through `use super::*`) and one module per subject: `boot_flow`,
`drive_flow`, `window_flow`, `menu_flow`, `input_flow`, `pacing`,
`context_flow`, `traced`, `hosted_flow`, `pad_flow`, `touch_flow`,
`settings_flow`, `console_flow`, `paths_and_errors`. None takes the name of a
production module, which the glob import would shadow. The traced tests run
themselves again by exact name through `in_a_traced_process`, so those names
change in the same commit; a stale one fails.

## `screenshot.rs`

`screenshot.rs` keeps the `Scene` enum, the module list and re-exports,
`SceneState`, `ForwardScene`, `UiContent`, the `place` helpers, `plate_mesh`
with `specular_cluster_bounds` and `SPECULAR_QUAD_UV`, `dimmed_sun`, the pyramid
constants, `dunes_camera` with its two constants, and `MAX_DIMENSION`. The
sibling modules import those from the parent today and keep doing so. Every
public fixture function is re-exported, since the golden suites of the apps call
them.

| New module           | Holds                                                                                                             | About lines |
| -------------------- | ----------------------------------------------------------------------------------------------------------------- | ----------: |
| `offscreen`          | `OffscreenSetup`, `PendingOffscreen`, `OffscreenError`, `OpenPhase`, `DeviceProbe`, the setters                   |       1,000 |
| `offscreen/readback` | `read_buffer`, `draw_and_readback`, `begin_readback`, `finish`, `PendingReadback`, `channel_order`, `SCENE_CLEAR` |         500 |
| `probes`             | the probe grid, leak and bounce fixtures                                                                          |         700 |
| `probes/volumes`     | the clipmap, scroll, slab and sealed fixtures                                                                     |         700 |
| `lights`             | the scene lights, suns, spot, spot and point shadows, area and fill lights                                        |         850 |
| `screen_space`       | the ambient occlusion, bloom, antialiasing and reflection fixtures                                                |         750 |
| `sky`                | the atmosphere, sun disc, mirror and sky ambient fixtures                                                         |         640 |
| `materials`          | the alpha mask and double sided fixtures                                                                          |         740 |
| `specular`           | the specular antialiasing fixtures                                                                                |         510 |
| `sprite_scene`       | the sprite scene and `ui_draw_list`                                                                               |         200 |

Helpers that cross the new modules, each with one home:

- `plate_mesh`, `specular` and `materials` all use `specular_cluster_bounds` and
  `SPECULAR_QUAD_UV`, so those stay in the parent. `SPECULAR_ALIGNMENT_SLACK`
  stays in `specular`.
- The imports between the new modules run one way: `materials` from `probes` and
  `specular`, `sky` from `probes` (its room, camera and sun), `screen_space`
  from `lights` (`spot_floor`), and `offscreen` from `sprite_scene`, whose
  sprites it draws. `probes`, `volumes`, `sky`, `screen_space` and `materials`
  also import `OffscreenError` from `offscreen`, which imports nothing from
  them.
- `offscreen` needs `pub(super)` for what the tests of `screenshot` reach:
  `open_on`, `probe_on`, `start_device`, `block_open`, `PendingOffscreen`'s
  fields, `OpenPhase`, `RING_IMAGES` and `builtin_scene_build`.
- `screenshot/build.rs` takes everything through `use super::*`, so
  `screenshot.rs` imports each fixture it names.

## `present.rs` and its tests

`present.rs` keeps the types: `Presenter`, `PendingPresenter`, `OpenStage`,
`OwnedPick`, `PresenterDesc`, `PresentError`, `FrameOutcome`, `SwapchainConfig`,
`swapchain_config`, `composite_alpha_for` and `Transparency`, with `Presenter`'s
accessors and `destroy`.

| New module     | Holds                                                                                               | About lines |
| -------------- | --------------------------------------------------------------------------------------------------- | ----------: |
| `open`         | the `open*` entry points, `SharedGpu::open`, `PendingPresenter`'s impl, `start_open`, their helpers |         600 |
| `adapter_walk` | `StartRefusal`, `start_device`, `finish`                                                            |         450 |
| `pacing`       | `Pacing` and the presenter's pacing methods                                                         |         370 |
| `frame`        | `request_frame` to `drain`: acquire, submit, present, resize, reconfigure                           |         500 |

Tests call `PendingPresenter::new`, `start_device`, `present_to_wait_for` and
`Pacing::resolve`, so those need `pub(super)`.

The tests split beside the children that exist (`backend_walk`, `frame_gate`,
`present_hook`, `shared`): `harness`, `pacing_flow`, `open_flow`,
`transparency`, `feedback`, `offscreen`, `submission`, `reconfigure`, `traced`.
The traced tests name themselves by exact path, and a comment in
`crates/crcbl-app/Cargo.toml` names the file.

## The other files

- **`args.rs` of `crcbl-cli`:** children `project` (`new`, `run`, `build`),
  `screenshot`, `capture` (`profile`, `replay`), `crpix`, `lod` (with `import`),
  `bench`, `sim` and `settings`, each with its usage text, its argument type and
  its `parse_*`. `args.rs` keeps the root usage, `Command`, `parse`, the flag
  readers and the name checks. `save_args.rs` and `scene_args.rs` stay where
  they are. Two things in `docgen.rs` move with it: `PARSER` names each new
  file, and `body` accepts `pub(super) fn`.
- **`cli.rs`:** the root stays the test binary and keeps the helpers. Each child
  is declared with `#[path = "cli/…"]`, or Cargo builds it as a binary of its
  own.
- **`scene_edit.rs`:** `error` (`EditError` and its impls), `picking` (`pick` to
  `placed`), `editing` (`record_edits` to `redo`), `perform` (`perform_valid` to
  `replay`, and `Performed`), `loading` (`load`, the collider sync, `widen`,
  `narrow`, `asset_root`). `Performed` and the moved methods are `pub(super)`.
  The parent imports `load`, `memory_source` and the sync functions back, so the
  siblings' `use super::…` lines do not change.
- **`host.rs`:** `admission` (`drain_pending` to `reply`, `banned` and the ban
  methods), `messages` (events, edit replies, scene fetches), `counters` (the
  counter accessors). `Host`, the tick, `drain_peers` and `rehello` stay.
- **`lib.rs` of `crcbl-client`:** `handshake` (with `reconnect`),
  `interpolation` (`InterpolatedState`, `Frame`, playback), `send` (console sets
  and edits), `recv` (snapshots, control, acks). `hold` stays, since
  `scene_fetch` imports it. Tests call `playback_pair`, `send_hello` and
  `recv_snapshots`, so those become `pub(super)`.
- **`debug_console.rs`:** `commands` takes `EngineLink`, `BindAsk`, the
  `concommand!` functions and the binding helpers. `lib.rs` names those
  functions, so each is re-exported. The console name guard reads `src/`
  recursively, so it still finds them.
- **`web.rs`:** `logger` takes the log queue and its exports, `exports` takes
  `web_exports!`. `logger` is not called `log`, which is a crate the code inside
  it names. The tests stay. What they reach becomes `pub(super)`: `LOG`,
  `LOGGER`, `LogQueue`'s `lines` and `current`, and the line limits.
  `App::frame` calls `note_frame_time`, so that does too.

## Long functions

Every production function over 100 code lines has a verdict.

| Function (lines)                       | Verdict and steps                                                                                     |
| -------------------------------------- | ----------------------------------------------------------------------------------------------------- |
| `SceneState::open` (437)               | cut: each fixture module gets an `open` for its scenes; the `match` stays and dispatches              |
| `Loop::frame_body` (394)               | cut, at the steps under this table                                                                    |
| `Presenter::start_device` (182)        | cut: the pick, the surface, the ranking, the probe, the opaque fallback, the refusal text, the device |
| `parse_bench` (164)                    | cut the checks after the loop only; `docgen.rs` reads the flags from this body                        |
| `EditError`'s `fmt` (156)              | leave: one arm per variant                                                                            |
| `catalogue` (117)                      | leave: a table                                                                                        |
| `parse_settings` (116)                 | leave: `docgen.rs` reads its verbs from this body                                                     |
| `specular_plate_mesh` (114)            | leave: one mesh                                                                                       |
| `OffscreenSetup::begin_readback` (113) | cut: the scene's graph into a `SceneState` method, apart from the copy and the submit                 |
| `Server::handle_hello` (105)           | cut: the reconnecting arm                                                                             |
| `parse_crpix` (105)                    | leave: one flag loop                                                                                  |
| `Host::drain_peers` (102)              | cut the edit and fetch loops after the receive loop; the hello arm needs too many inputs              |
| `apply` in `stage.rs` (135)            | leave: one arm per key                                                                                |
| `build` in `ui_tree.rs` (125)          | leave: one scene's styles and tree                                                                    |
| `frame` in `ui_widgets.rs` (110)       | leave: one page of widgets                                                                            |
| `run` in `crpix_cmd.rs` (103)          | cut: read, check, write                                                                               |
| `Common::consume` (101)                | leave: one arm per flag                                                                               |
| `PeerSession::send_snapshot` (101)     | leave: one line over, and `take_timing` must stay after the first two early returns                   |
| `report` in `bench/phys.rs` (101)      | leave: one text and one JSON object                                                                   |

`frame_body`'s steps, in order:

1. Take `prompting`, `capturing`, `menu_input` and `console_showing`. They are
   read before the pump on purpose. Pass them as one value. Where the code uses
   a snapshot, keep the snapshot; where steps 4 and 5 read live state, keep the
   live read.
2. Pump the shell, Steam and the pads.
3. Route pointer, touch, buttons, wheel and drops, and pass on the game's
   pending frame limit and setting change.
4. Toggle and draw the console, and drain its asks.
5. The debug overlay toggle, focus loss, pause and the UI input contexts.
6. Fullscreen, the mode check, destroyed, close and resize.
7. Pace, `frame_clock.update`, `tick_confirm`, the debug record and
   `set_frame_timing`.
8. Tick.
9. Draw.
10. `reconcile_pointer_mode` and `reconcile_cursor`.
11. Present, and `budget.record` last. This step owns the present span, which
    opens only when the frame is not held and closes before `sample_counters`.

A step that can end the loop (a `Flow::Stop`) or fail returns
`Result<Option<ExitReason>, LoopError<G::Error>>`. The other spans stay in
`frame_body`, and the input span still closes before the pace span, inside the
frame span.

## Names

The frame's rename, and what goes with it. None has an alias. The tick rate
names share one `Breaking` entry, and the settings key has its own.

| Old                                               | New                         | Kind            | Seen by a user                                                                                                                    |
| ------------------------------------------------- | --------------------------- | --------------- | --------------------------------------------------------------------------------------------------------------------------------- |
| `crcbl sim --tick-rate`                           | `--tick-hz`                 | CLI flag        | yes: change scripts; the old one exits 2                                                                                          |
| `"tick_rate"` in `sim --json` and `replay --json` | `"tick_hz"`                 | JSON key        | yes: change what reads it                                                                                                         |
| `crcbl::args::MAX_TICK_RATE`                      | `MAX_TICK_HZ`               | public constant | `apps/sandbox/src/args.rs` changes with it                                                                                        |
| `MAX_TICK_RATE` of `crcbl-cli`                    | gone; it uses the one above | constant        | no                                                                                                                                |
| `DEFAULT_SIM_TICK_RATE`                           | `DEFAULT_SIM_TICK_HZ`       | constant        | no                                                                                                                                |
| `SimArgs::tick_rate`                              | `tick_hz`                   | field           | no                                                                                                                                |
| `engine.video.fov`                                | `engine.video.fov_degrees`  | settings key    | yes, if set: `crcbl settings set` writes it unchecked, and `settings list` then shows the old key as `unknown`, one nothing reads |

Neither new constant name is in use today, and `crcbl sim` has no `--tick-hz`.
The `docgen.rs` lookup of `tick-rate` changes in the same commit. The
recording's own `tick_rate`, the header field and its accessor in
`crates/crcbl-store/src/replay.rs`, stays.

**Environment variables.** The ones these crates define carry the `CRCBL_`
prefix.

**Settings keys.** Audited: the keys of `engine.video`, `engine.audio` and
`engine.starting_quality` are dotted TOML in snake case. `fov` is renamed now,
while nothing reads it. `frame_limit` has no unit either, but players save it:
see the decision below.

## Rust idiom

- **`#[allow]` with no `reason`,** 14, found by reading each hit of
  `git grep '\[allow('` over the area's `src/`. Seven silence pedantic lints,
  which the workspace does not enable: delete them (four `cast_precision_loss`,
  the cast in `narrow`, `needless_pass_by_value` on the wasm `sleep`, and the
  casts in `scene_physics/tests.rs`). The other seven become
  `#[expect(…, reason = "…")]`: five `missing_debug_implementations`,
  `large_enum_variant` on `OpenPhase`, `too_many_arguments` on `ssr_forward_on`.
- **`mod.rs`:** one, `bench/mod.rs` of `crcbl-cli`.
- **One home:** `READBACK_DEADLINE` is defined in both `crcbl::screenshot` and
  `crcbl_app::readback`; the first becomes a `pub use` of the second.
  `MAX_TICK_RATE` is in the names table.
- **None found:** `.unwrap()` in production lines (outside `#[cfg(test)]`
  modules and test files) and `fn get_…`.

## Slices, in build order

One slice per source file. A slice with tests to move does that first, in a
commit of its own, then splits the suite, then moves one module a commit, by a
script driven by item names that stops at an item it does not know.

**Moves.** Each is proven by the line comparison, shown to catch a planted
change, and by the test names before and after, compared by their last segment
with duplicates counted.

- **E1:** `bench/mod.rs` to `bench.rs`.
- **E2:** `engine.rs`. Clippy runs over the whole workspace with all targets,
  since the macro bodies compile only in the apps.
- **E3:** `screenshot.rs`.
- **E4:** `present.rs` and its tests.
- **E5:** `args.rs`, with `docgen.rs`. Proof for `PARSER`: leave one new file
  out and see the parser test fail.
- **E6:** `cli.rs`.
- **E7:** `scene_edit.rs`.
- **E8:** `host.rs`.
- **E9:** `lib.rs` of `crcbl-client`.
- **E10:** `debug_console.rs`.
- **E11:** `web.rs`, checked for `wasm32` as well. The log test cited in
  `docs/notes/tooling.md` stays in `web.rs`. Drop the `crates/crcbl/src/web/`
  entry that `tools/check-doc-citations.sh` allows.
- **E12:** the tests of `crcbl-server`'s `lib.rs`.

Every move slice then greps the docs and comments for its file name and for the
names it moved, and fixes what now points at the wrong file (see "What breaks
silently").

**Cuts,** one a commit, each proven by putting the pieces back.

- **E13:** `frame_body`. Putting the pieces back is all the proof the tests give
  today: the trace test runs one quiet frame, and no golden runs `Loop`. So a
  commit of tests goes first: destroyed and close requested in one pump, F11 and
  destroyed in one pump, and focus loss with several contacts held, one of them
  on a menu (the test there is holds one).
- **E14:** `SceneState::open`, and `begin_readback`, which records every
  offscreen golden. Either can change a pixel: add the GPU byte proof of
  [plan 64](64-file-splits-render.md), "Pixels and hashes".
- **E15:** `start_device`. Keep both behaviours: a refusal destroys the surface
  before it builds its text, and a failure of `swapchain_config` or
  `request_device` does not.
- **E16:** `drain_peers`, `handle_hello`, `parse_bench`, `run` of
  `crpix_cmd.rs`.

**Renames and idiom.**

- **E17:** first, `crcbl-cli` drops its own `MAX_TICK_RATE`, in a commit of its
  own. Then the tick rate names and the JSON keys, one commit. Then
  `fov_degrees`, one commit, with `docs/notes/backends.md`. The tick rate commit
  takes `docs/notes/samples.md`, which names `MAX_TICK_RATE`.
- **E18:** the `allow`s, then `READBACK_DEADLINE`, a commit each.

## What breaks silently

- **A dropped test.** A test module left undeclared compiles nothing and fails
  nothing. Only the name comparison sees it.
- **`docgen.rs` and the parser.** A new file missing from `PARSER`, a
  `pub(super) fn` that `body` does not match, and an option matched in a helper
  all fail its test. A **value** word matched in a helper does not: the test
  only checks the words it finds. So cuts leave every match in its `parse_*`.
- **A renamed JSON key.** A script reading `tick_rate` gets nothing and no
  error. The `Breaking` entry is all that tells it.
- **Prose that names a file.** The split files stay, so
  `tools/check-doc-citations.sh` passes while "in `engine.rs`" becomes wrong.
  Such mentions are in `docs/notes/` (`backends.md`, `samples.md`, `process.md`,
  `tooling.md`, `rendering.md`), `docs/plan/22-replay.md` and
  `docs/plan/sample/10-sparks.md` (both name `args.rs`),
  `web/tools/browser-e2e.mjs`, `tools/run-sample-golden.sh` (`start_device` of
  `screenshot.rs`), `crates/crcbl/Cargo.toml`, the doc of `crcbl-golden` and
  `crates/crcbl-render/src/scene.rs` (the alpha mask of `screenshot.rs`). The
  comments in `crates/crcbl-hal/src/null/` name `engine.rs`, and one already
  points at `start_device`, which is in `crcbl-app`.
- **Other targets.** A missing import under a `wasm32`, macOS or Windows `cfg`
  does not fail a Linux run.
- **Log targets** gain a segment. A filter on the parent module still matches,
  and no filter or check was found that names one exactly.

## Checks

The frame's checks. In this area as well:

- E2 and E13 run the workspace's clippy and tests, not `-p crcbl`.
- The `cargo doc` gate with `--document-private-items` catches a broken
  intra-doc link after each move.
- The windowed, browser and device suites prove E4, E11, E13 and E15 in CI only.

## Order against other work

- The frame puts this area after WebGPU and Render. Nothing in plans 63 and 64
  edits these files.
- Split first: plan 54 adds a recovery arm to the engine's acquire and present
  paths and an Android front end; plan 60 adds `crcbl::profile`, console
  commands and CLI verbs; plans 22 and 26 add to `crcbl-cli` and `crcbl-client`.
  Plans 55 and 56 put their code in crates of their own.
- The open pull requests on 2026-12-23 (45, 46 and 49) change manifests, the
  lockfile and `ci.yml`.

## Left alone, and decisions for the owner

Left alone: the files marked "leave" above, `Loop`'s field list, and the other
settings keys.

1. **`engine.video.frame_limit` carries no unit. Rename it to
   `frame_limit_hz`?** Players save this key, so a rename drops their limit
   unless the engine warns on the old one. Recommended: no. If yes, warn on the
   old key.
