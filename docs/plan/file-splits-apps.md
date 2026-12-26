# Files into modules: Apps

**Status:** planned 2026-12-23, on the owner's request. Nothing is done. The
frame, the sizes and the checks every area shares are in
[file splits](file-splits.md).

The area is `apps/`: the demos, the sandbox, the editor, the viewer and the
crates beside them. Outside the area only `crcbl-cli` depends on an app: on
`editor`, for its scene vocabulary and `Document`. `editor` depends on
`breakout`, `puppet` and `towers`. The [frame](file-splits.md)'s order puts only
Web and CI after it. [The library splits](file-splits-libraries.md)' L43 and L44
wait for its moves, and A9 goes before
[the web and CI splits](file-splits-web-and-ci.md)' C3. A slice that touches
those three apps or `editor` also runs the tests of `editor`
(`tests/vocabularies.rs`, `app/tests/towers_field.rs`) and of `crcbl-cli`.

The moves and cuts change no command-line flag, config key, file format or
asset. Two of the renames do (see "Names"). Every path another module or test
uses stays through a move, by a `pub use` in the file the item leaves.

## What was read

- Read in full, comments skimmed: the production code of every file past 1,500
  production lines.
- Read by item list, with each `impl`'s signatures: the files from 1,000 to
  1,500 lines.
- Read: every function over 100 lines of code.
- Read by item list only: `horde`'s `game/tests.rs` and `sundial`'s golden
  suite. The inline test modules were not read. A slice reads its file whole
  first, and reports a seam that does not hold.
- Not read for a second responsibility: the files under 1,000 production lines.

## The files

Sizes are production and test lines, from the frame's survey.

| File                           | Sizes         | Verdict                                         |
| ------------------------------ | ------------- | ----------------------------------------------- |
| `apps/horde/src/game/tests.rs` | 0 / 4,490     | split by subject                                |
| `apps/horde/src/game.rs`       | 4,143 / 0     | nine modules                                    |
| `apps/sundial/tests/golden.rs` | 0 / 4,047     | split by claim, one test binary                 |
| `apps/asteroids/src/game.rs`   | 2,424 / 2,778 | tests out; `intent`, `rocks`, `ship`, and two   |
| `apps/viewer/src/app.rs`       | 1,975 / 2,587 | tests out; `documents`, `boot`                  |
| `apps/editor/src/app.rs`       | 2,451 / 0     | `draw`, `overlay`, `rig_file`, `actions`        |
| `apps/editor/src/panel.rs`     | 2,121 / 620   | tests out; `outliner`, `toolbar`, `edits`, more |
| `apps/towers/src/game.rs`      | 1,919 / 1,076 | tests out; `command`, `served`, `view`          |
| `apps/breakout/src/game.rs`    | 1,506 / 1,795 | tests out; `intent`                             |
| `apps/towers/src/app.rs`       | 1,531 / 1,117 | tests out; `controls`, `boot`                   |
| `apps/breach/src/game.rs`      | 1,517 / 753   | tests out; `intent`, `warmup`, `view`           |
| `apps/puppet/src/map.rs`       | 1,485 / 1,000 | `draw`: the map as drawn                        |
| `apps/viewer/src/gpu.rs`       | 1,444 / 1,033 | `reload`: swapping the scene on screen          |
| `apps/towers/src/map.rs`       | 1,301 / 690   | `draw`: the map as drawn                        |
| `apps/options/src/app.rs`      | 1,429 / 1,938 | `rows`: what the menu shows and reads back      |
| `apps/lantern/src/room.rs`     | 1,442 / 1,402 | leave: one authored room, its constants shared  |
| `apps/shard/src/game.rs`       | 1,328 / 837   | leave: one simulation and its facade            |
| `apps/flappy/src/game.rs`      | 1,307 / 1,191 | leave: one simulation and its facade            |
| `apps/orbit/src/game.rs`       | 1,300 / 327   | leave: one flight simulation and its facade     |
| `apps/shard/src/app.rs`        | 1,221 / 981   | leave: one hosted game and its start-up         |
| `apps/tumble/src/bridge.rs`    | 1,087 / 114   | leave: one room                                 |
| `apps/lantern/src/gpu.rs`      | 1,019 / 387   | leave: one GPU bundle                           |
| `apps/breach/src/app.rs`       | 1,017 / 897   | leave: one hosted game and its start-up         |

In `room.rs` every constant feeds the meshes, the lights and the cameras
together, and `room` is one table of them. A cut would separate numbers that
change together.

## New modules

A demo is read as documentation. So the parent keeps the thing the demo is
about: the state, the tick in order and the public facade, except where noted.
Its module doc names the children in reading order. Line counts are production
lines that move, measured from item spans; they are a guide, not a limit.

### `horde`

| New module      | Holds                                                      | About lines |
| --------------- | ---------------------------------------------------------- | ----------: |
| `game/facade`   | `Setup`, `GameError`, `RenderState`, `Game` and its `impl` |         940 |
| `game/steering` | `steer_enemies`, the steering pool, `separation_push`      |         350 |
| `game/field`    | props, `push_out_of_props`, the arena clamp                |         330 |
| `game/loot`     | pickups, potions, `collect_pickups`                        |         300 |
| `game/combat`   | bolts, `fire`, sweeps, contact damage                      |         340 |
| `game/spawn`    | the spawn table, arc, kind and jitter                      |         260 |
| `game/level`    | upgrades, `Stats`, levelling, freezing the field           |         240 |
| `game/intent`   | actions, `Intent` and its wire bytes, `BINDINGS_RON`       |         230 |
| `game/enemy`    | `EnemyKind`, `Enemy`, `EnemyView`, push and remove         |         180 |

`game.rs` keeps the constants of the arena and the player, `Facing`,
`GameState`, `GameLogic`, `HordeModule`, `lock`, `run_tick`, `restart`,
`drive_player`, `place_player`, `read_player`, `refresh_views` and
`with_physics`, about 970 lines. The facade is out here because it is most of
what takes the file past the limit. The weapon constants and `staff_muzzle` go
to `combat`. The imports run one way:

- `enemy` and `field` import no sibling.
- `loot` imports `enemy` and `field`.
- `combat` imports `enemy` and `loot`.
- `level` imports `combat` (`Stats::default`) and `loot`.
- `intent` imports `level` (`UPGRADE_CHOICES`).
- `spawn` imports `enemy` and `field`; `steering` imports `enemy`.

`game/tests.rs` keeps `Harness`, `autopilot`, `distance_to_segment`,
`MOVEMENT_CORRIDOR_SEED` and the other shared helpers. Its tests go to children
by the section comments it already has: the arena, the player and the arena's
rules, the props, seeking, the weapon, contact and death, the title screen,
spawning, the entity lifecycle, determinism, the movement action, pickups and
the level-up, potions, audio, the record, the scale fixture.

### `editor`

| New module       | Holds                                                         | About lines |
| ---------------- | ------------------------------------------------------------- | ----------: |
| `app/actions`    | `act`, the clipboard verbs, `nudge`, play verbs, status texts |         320 |
| `app/draw`       | `draw`, `shelve`, `rebuild`, `renderer_for`, `sun`            |         240 |
| `app/overlay`    | selection, bone, ragdoll and drop debug lines                 |         230 |
| `app/rig_file`   | writing and stepping the rig file                             |         160 |
| `app/drop.rs`    | gains `toggle_drop`, `end_drop`, `advance_drop`               |          60 |
| `app/files.rs`   | gains `save`, `save_in_place`, `report_saved`                 |          70 |
| `panel/outliner` | rows, the row menu, renaming, following the selection         |         380 |
| `panel/style`    | `EDITOR_CSS`                                                  |         150 |
| `panel/edits`    | `apply_edits`, `apply_environment_edits`, `gesture_for`       |         130 |
| `panel/toolbar`  | `Tool`, `build_toolbar`                                       |          90 |
| `panel/lookups`  | the accessors that say where the last frame put a control     | not counted |

`app.rs` keeps `Editor`, start-up and `frame`, about 1,380 lines. `panel.rs`
keeps `Panels` and `frame_with_rig`, under 1,400. `Editor` and `Panels` keep
their fields; each child is an `impl` block.

### `asteroids`

| New module     | Holds                                                    | About lines |
| -------------- | -------------------------------------------------------- | ----------: |
| `game/rocks`   | `RockSize`, `Rock`, `Flash`, waves, shattering, tumbling |         360 |
| `game/ship`    | turning, thrust, collision, respawn                      |         250 |
| `game/bullets` | `Bullet`, firing, sweeps, expiry                         |         160 |
| `game/wrap`    | the field's size, wrapping and teleporting               |         140 |
| `game/intent`  | actions and `Intent`                                     |         100 |

`Flash` goes to `rocks`, which makes it, so `bullets` imports `rocks` and not
the other way. `game.rs` keeps about 1,400 lines.

### `viewer`

| New module      | Holds                                                               | About lines |
| --------------- | ------------------------------------------------------------------- | ----------: |
| `app/documents` | re-export watch, background open, dropped files, the shelf, `adopt` |         610 |
| `app/boot`      | `run`, `start`, `with_shell`, `assemble`, `PendingLoop`             |         240 |
| `gpu/reload`    | `NextScene`, `Built`, `Background`, `Load`, `reload`, `install`     |         350 |

`app.rs` and `gpu.rs` each keep about 1,100 lines. The name is `documents`
because `opening` is taken by `crate::opening`.

### `towers`

| New module     | Holds                                                           | About lines |
| -------------- | --------------------------------------------------------------- | ----------: |
| `game/command` | `Controls`, `Intent` and its bytes, `Refusal`, `Sender`         |         210 |
| `game/served`  | `TowersModule`, `FieldReplica`, `server_world`, `Field`         |         180 |
| `game/view`    | `RenderState`, `Stats` and its debug section                    |         180 |
| `app/boot`     | `run`, `serve`, start-up, `assemble`, resuming                  |         320 |
| `app/controls` | the `ACTION_*` names, `KIND_KEYS`, `action_map`, the dev camera |         120 |
| `map/draw`     | mesh slots, materials, `scene`, `Field`, `place`                |         490 |

`Stage`, its `impl` and the tick stay in `game.rs`, about 1,350 lines:
`checkpoint` and `play` read `Stage`'s private fields, and the file is under the
limit with the tick in it. `impl_pending_loop!` stays in `app.rs` and imports
`open_the_window` and `assemble` from `boot`.

### `breach`, `breakout`, `puppet`, `options`

| New module                | Holds                                            | About lines |
| ------------------------- | ------------------------------------------------ | ----------: |
| `breach`: `game/view`     | `Scene`, `RenderState`, the stats                |         280 |
| `breach`: `game/intent`   | `Controls`, `Intent`                             |         160 |
| `breach`: `game/warmup`   | the scripted opening and `aim_at`                |         110 |
| `breakout`: `game/intent` | `Intent` and its bytes                           |         120 |
| `puppet`: `map/draw`      | `scene`, `Character`, `place`, `PlaceError`      |         390 |
| `options`: `app/rows`     | `menu_kind`, the row hints, `reconcile_controls` |         330 |

`breach` keeps about 970 lines, `breakout` 1,390, `puppet` 1,100 and `options`
1,100. `breakout` is just past the limit, so only its wire format moves and the
tick stays. `puppet`'s scene rows, validation, `include_str!` chunks and
colliders stay in `map.rs`.

### The sundial golden suite

`golden.rs` keeps the fixtures: `Pose`, `Arm`, `draw`, `save`, `check_golden`
and their helpers. It also keeps what two groups share: `LIT_PAVEMENT`,
`acne_block` and `speckle_percent` (used by `acne`, `bias` and `atlas`), and
`CONTACT_DARKENING` and `OPEN_PAVEMENT_TOLERANCE` (used by `penumbra` and
`plaza`). The tests go to `golden/` beside the images: `penumbra` (with
contact), `seam` (with the replayed sun), `atlas` (with the cascade overlay),
`sky`, `plaza` (the goldens), `acne`, `bias` and `cascades`. Each needs
`#[path = "golden/x.rs"] mod x;`. A file placed beside `golden.rs` would become
a second test binary, which the runner does not run.

## What a move has to get right

- **Visibility.** A child sees its parent's private items and fields. The
  reverse is not true, and siblings do not see each other's. `horde`'s `Game`
  moves to `facade` while `game/tests.rs` reads its `shared`, `session` and
  `sim_time`; the parent and siblings read the fields of `Enemy`, `Bolt`,
  `Pickup`, `Intent` and, in `asteroids`, `Rock`. So each field and inherent
  method read from outside its new module becomes `pub(super)`. No item becomes
  more visible than that.
- **Test-only imports.** An item only the tests use is imported in the tests. A
  `use` in the parent that only tests need fails `-D warnings`.
- **`include_str!`** is relative to the file. `BINDINGS_RON` moves with
  `horde`'s `intent`, so its path gains one `../`. It is the only include that
  moves.
- **`#[path = "game/tests.rs"]`** in `horde`'s `game.rs` comes off in the first
  slice. It is redundant, and a file loaded through `#[path]` looks for its
  children beside itself, not under `game/tests/`.
- **Inline test modules** go to `x/tests.rs` under the same module name. So
  `editor`'s `panel/tests/*.rs` and `towers`' `use super::tests::…` still
  resolve.
- **`wasm32`.** `viewer`'s `app.rs` and `gpu.rs` and `towers`' `app.rs` and
  `game.rs` gate items on it. Their slices lint that target before they land.

## What proves equal behaviour

`ci.yml` and `pages.yml` run on a pull request, on a push to `main` and by hand,
not on a branch push. Every app with a binary runs windowed in `ci.yml`
(`tools/run-samples-windowed.sh`, and `tools/check-windowed-samples.sh` holds
the list complete). That proves start-up, `SAMPLE_FRAMES` frames, no leaked
objects and a silent validation layer, not behaviour.

| App         | Besides unit tests and the windowed run                               |
| ----------- | --------------------------------------------------------------------- |
| `horde`     | goldens, headless `vk`, the browser gate, the threaded browser gate   |
| `sundial`   | goldens and shadow claims, the browser gate                           |
| `asteroids` | goldens, headless `vk`, the browser gate                              |
| `breakout`  | goldens, `tests/headless.rs`, headless `vk`, the browser gate         |
| `viewer`    | its tests on lavapipe with validation, the browser gate               |
| `towers`    | the browser gate; a committed save, `run-v2.crb`                      |
| `breach`    | the browser gate                                                      |
| `puppet`    | the browser gate; `editor`'s and `crcbl-cli`'s tests                  |
| `options`   | the browser gate                                                      |
| `editor`    | `tests/vocabularies.rs` and `app/tests/`: no golden, no browser build |

The threaded gate is `web/run-horde-threads-e2e.sh` (`ci.yml`'s
`jobs-worker-e2e`), and it checks the steering that A2 moves.

The golden runners fail when no test ran and when no device line is printed. The
windowed gate has a self-test that must fail.

**What no job does.** No step launches an app binary on Windows or macOS; those
jobs run the tests. The demo gates run on Linux only: `probe-macos` is switched
off (`if: false`) and `probe-windows` runs the probe page, not the demos.
`editor` is linted for `wasm32` and never run there.

**The weak spot:** the determinism tests compare two runs of one build. A cut
that reorders a tick passes them. `tumble` pins its hash
(`the_hash_at_the_check_tick_is_the_pinned_one`). No other app of a cut pins a
whole-state hash.

### The state probe

For a cut of a tick or of a world set-up, the slice first writes a throwaway
test on the old tree. It hashes every field of the simulation state (`GameLogic`
or `Stage`; view buffers and scratch aside) after construction and after every
tick, from tick 0, and keeps the whole sequence. `horde`'s `by_entity` and
`pickup_by_entity` are `HashMap`s, whose order differs in every process, so the
probe hashes their entries sorted by entity. The new tree must give the same
sequence on the same machine.

A set-up cut (A16, A18, A19) moves code that builds the physics world, and the
state holds little of it: `breakout`'s `GameLogic` has no ball velocity, body or
collider. So at tick 0 the probe also hashes, for every entity of the `World`,
its transform, its body's velocity and its collider's bounds, layers and trigger
flag (`PhysicsSystem::collider_of` and `world`). No accessor returns a
collider's shape, so two shapes with the same bounds are not told apart.

- `towers` starts from `Stage::hash_state` and adds what it leaves out: creep
  health, `along` and `slow`; each bolt's `heading`, `target`, `damage` and
  `burst_m`; each tower's ready time and `fired_at`; `released`, `played` and
  the refusals.
- `horde`'s test-only `state_hash` leaves out xp, level, the offer, the stats,
  the timers, the seed, and the run and spawn counters, which A16 initialises.
  The probe adds them and every other field.
- `asteroids` and `breakout` have no state hash. The probe writes one.

The script of inputs must reach these, and the probe asserts that it did:

- **A16, `horde`:** start, walk, a kill, a level-up with an upgrade taken, a
  potion, death, restart, and ticks of the second run.
- **A17, `towers`:** each tower kind, an upgrade, a refused command, a wave sent
  early, a slowed creep, each bolt outcome (flying, spent, hit), a leak, a loss,
  a win, the restart after `RESTART_S`, a restart command, and a tick with no
  players after play.
- **A18, `asteroids`:** start, thrust, fire, a split down to the smallest rock,
  a cleared wave, a death and respawn, game over, restart.
- **A19, `breakout`:** launch, bounces off paddle, wall and brick, a lost ball,
  game over, a cleared board, restart.

Before the cut, the probe is shown red: a planted swap of two steps, or one
changed starting value, must change the sequence. The probe is not committed.

`bare`, `sandbox`, `quarry`, `crcbl-sample-test` and `render-harness` have no
slice that moves code, apart from the idiom slices.

## Long functions

Every function over 100 lines of code.

| Function (lines)                       | Verdict and steps                                                                 |
| -------------------------------------- | --------------------------------------------------------------------------------- |
| `editor` panel `frame_with_rig` (239)  | cut: build the tree; emit; keep the keys; apply edits; follow-ups                 |
| `editor` `Editor::frame` (236)         | cut: pump; window events; viewport input; panel input and rig; carry out; advance |
| `tumble` `Bridge::new` (151)           | cut: `cradle`, `deck`, `stairs`, in this order, so joints keep their order        |
| `tumble` page `draw` (151)             | cut: one row function per view, beside `contact_rows`                             |
| `viewer` `demo_glb` (147)              | cut: one part's buffers; the clip's buffers; the JSON                             |
| `options` `menu_kind` (146)            | cut: quality, faders, render scale, cycled rows, effects, window rows             |
| `editor` `kind_desc` (142)             | leave: one exhaustive match                                                       |
| `editor` `keys::map` (137)             | leave: one binding table                                                          |
| `shard` panel `draw` (134)             | cut: `draw_cells`, `draw_items`, as `breach` has them                             |
| `towers` `run_team_tick` (133)         | cut: commands; restart; creeps and leaks; bolts; towers fire; outcome             |
| `sandbox` `args::parse` (132)          | leave: one flag table                                                             |
| `breakout` `Game::build` (132)         | cut: spawn the board; declare the actions                                         |
| `towers` `save::payload::decode` (129) | cut: read the counters; check them against the entities                           |
| `editor` `Editor::draw` (118)          | cut: the debug lines; the render graph                                            |
| `towers` `args::parse` (118)           | cut: the flag loop; the checks across flags                                       |
| `asteroids` `with_balance` (115)       | cut: declare the actions; the first state                                         |
| `editor` rig `build` (109)             | cut: the rig section; a body section; a joint section                             |
| `editor` inspector `build` (107)       | cut: a component section; the add menu                                            |
| `lantern` `Gpu::from_context` (106)    | leave: one bring-up, each failure destroying what came before                     |
| `breach` panel `draw` (105)            | leave: its drawing is already out; what is left is one drag                       |
| `lantern` `room` (104)                 | leave: one table of meshes and materials                                          |
| `horde` `Game::with_setup` (102)       | cut: the first `GameLogic`                                                        |
| `editor` `keys::actions` (101)         | leave: one ordered list of presses                                                |

## Names

The rule is `AGENTS.md`'s: a bare number that holds a duration names its unit,
with `_secs` as the example. The area splits before this one rename no name that
already carries `_S` or `_SECONDS`, so those stay. A name that gains a unit
takes `_secs`, or `_TICKS` for a count of ticks. Before 1.0 no old name keeps an
alias.

| Old                         | New                         | Kind                  | Who sees it                      |
| --------------------------- | --------------------------- | --------------------- | -------------------------------- |
| `respawn_delay`             | `respawn_delay_secs`        | `--balance` file key  | yes: rename it in your file      |
| `respawn_max_wait`          | `respawn_max_wait_secs`     | `--balance` file key  | yes: the same                    |
| `bullet_life`               | `bullet_life_secs`          | `--balance` file key  | yes: the same                    |
| `fire_cooldown` (`Balance`) | `fire_cooldown_secs`        | `--balance` file key  | yes: the same                    |
| `period` (`Sun`)            | `period_secs`               | scene file key        | yes: scene files and `scene set` |
| `BOLT_LIFE`                 | `BOLT_LIFE_SECS`            | constant, `horde`     | no                               |
| `FIRE_COOLDOWN`             | `FIRE_COOLDOWN_SECS`        | constant, `horde`     | no                               |
| `FIRE_COOLDOWN_FLOOR`       | `FIRE_COOLDOWN_FLOOR_SECS`  | constant, `horde`     | no                               |
| `SPAWN_INTERVAL_START`      | `SPAWN_INTERVAL_START_SECS` | constant, `horde`     | no                               |
| `SPAWN_INTERVAL_MIN`        | `SPAWN_INTERVAL_MIN_SECS`   | constant, `horde`     | no                               |
| `Stats::fire_cooldown`      | `fire_cooldown_secs`        | field, `horde`        | no                               |
| `FLASH_LIFE`                | `FLASH_LIFE_SECS`           | constant, `asteroids` | no                               |
| `PATROL_PERIOD`             | `PATROL_PERIOD_SECS`        | constant, `puppet`    | no                               |
| `SUN_PERIOD`                | `SUN_PERIOD_SECS`           | constant, `puppet`    | no                               |
| `LAMP_PERIOD`               | `LAMP_PERIOD_SECS`          | constant, `lantern`   | no                               |
| `TICK_PERIOD`               | `TICK_PERIOD_SECS`          | constant, `options`   | no                               |
| `DOLLY_PERIOD`              | `DOLLY_PERIOD_SECS`         | constant, `quarry`    | no                               |
| `DAMAGE_LIFETIME`           | `DAMAGE_LIFETIME_TICKS`     | constant, `hud`       | no                               |
| `HISTORY_EVERY`             | `HISTORY_EVERY_TICKS`       | constant, `bracket`   | no                               |
| `SCRUB_STEP`                | `SCRUB_STEP_TICKS`          | constant, `sundial`   | no                               |
| `STEP`                      | `STEP_SECS`                 | constant, `editor`    | no                               |

- **`--balance FILE`.** `Balance` has `deny_unknown_fields`, so an old key fails
  the run with an error. `assets/balance.ron` and the key list in `balance.rs`
  change with it.
- **The sun's `period`.** An old scene file fails to load for the missing key.
  The committed `sys/sun.ron`, the scene texts in `puppet`'s and `editor`'s
  tests, the property path in `tests/vocabularies.rs` and a user's `--scene`
  directory change, as do the `FieldError` path and message in `Sun`'s
  `Validate`. So does a `crcbl scene set` that names `period`. The inspector's
  label stays.
- **Fields and locals** that hold seconds or ticks under a bare name (`life`,
  `fire_timer`, `respawn_timer`, `spawn_timer`, `cooldown`, `age`, `elapsed`,
  `playtime`, `period`) take the suffix in one later slice. They were found by
  name pattern, not by reading every number, so the slice greps again. Points on
  the run clock named `…_at` or `…_until` are not durations and are left.

The one environment variable an app defines, `CRCBL_SHELF`, has the prefix. No
`mod.rs` and no `fn get_` were found under `apps/`. Moves add log target
segments; `CRCBL_LOG` matches by module prefix, so a filter on the parent still
matches.

## Rust idiom

- **`#[allow]` with no `reason`:** 148 of the 150 in `apps/`, counted over each
  attribute's whole text. 143 of them silence only `clippy::cast_*` lints, which
  the workspace does not enable: delete them. Two `too_many_arguments`
  (`editor`'s `app.rs` and `gizmo/drag.rs`) become `#[expect(…, reason = "…")]`.
  Three `unused_variables` in `towers` fire in one build only: they stay
  `#[allow]`, with a reason.
- **`painted`,** the greybox material, is the same function in `breach`,
  `puppet`, `sparks`, `towers` and `tumble`, and `shard`'s adds a roughness. It
  moves to `crcbl-greybox`, beside `grid_material`.
- **The loopback's first tick and each tick** are written out in nine `game.rs`
  files (`git grep 'server_ticks = server\.update'`): client, server, client,
  with a check that the session connected or that one server tick ran. The order
  is the loopback's knowledge: `crcbl::session::Loopback` gets the two methods.
  The per-tick one returns the client's last `alpha`, which `breakout` uses, and
  the server's tick count. `breakout` also asks the client whether it connected;
  the other method does.
- **Other copies, shared:** `toggled_effect` (`alcove`, `lantern`, `sundial`)
  becomes a method of `EffectRequest`; the physics calls of `spawn_static_box`
  (`breakout`, `flappy`) a method of `PhysicsSystem` that takes the entity,
  since `world.spawn` cannot be called from inside the system; `notice_line` and
  `connect_hint` (the lobbies of `sandbox` and `towers`) go to
  `crcbl::lan::lobby`; `viewer`'s `fixture.rs` uses `demo_model.rs`'s `glb`.
- **Left repeated:** `lock` (10 files) and `with_physics` (4) are one `std` or
  `World` expression over each app's own type. The start-up functions name each
  app's title, options and errors, and `impl_pending_loop!` already holds what
  they share. `web.rs` is one macro call. `best.rs` and `high_score.rs` already
  use `Record`.
- **Not audited:** `.unwrap()` on input. The hand-written `impl Error`s of the
  apps wait for the frame's one change.

## Slices, in build order

One source file per move slice. A slice with tests to move does that first, in a
commit of its own, then moves one module a commit, by a script driven by item
names that stops at an item it does not know.

**Moves.** Each is proven by the line comparison, shown to catch a planted
change, and by the test names before and after, compared by their last segment
with duplicates counted. It must not break the items' public paths. It then
greps the docs, scripts and comments for its file name and the names it moved.

- **A1:** `horde`'s `game/tests.rs`, with the `#[path]` off.
- **A2:** `horde`'s `game.rs`. Its comment in `web/run-horde-threads-e2e.sh`
  names the steering.
- **A3:** `sundial`'s `golden.rs`. A GPU run, here or in CI, shows the same
  tests run.
- **A4:** `editor`'s `app.rs`.
- **A5:** `editor`'s `panel.rs`.
- **A6:** `asteroids`' `game.rs`.
- **A7:** `viewer`'s `app.rs`, with a `wasm32` lint.
- **A8:** `towers`' `game.rs`, with a `wasm32` lint.
- **A9:** `towers`' `app.rs`, with a `wasm32` lint. The comments on `ACTION_*`
  in `web/demos/towers/main.js` and `web/tools/browser-e2e.mjs` change.
- **A10:** `breach`'s `game.rs`.
- **A11:** `breakout`'s `game.rs`.
- **A12:** `puppet`'s `map.rs`.
- **A13:** `towers`' `map.rs`.
- **A14:** `viewer`'s `gpu.rs`, with a `wasm32` lint.
- **A15:** `options`' `app.rs`.

**Cuts,** one a commit, after that file's moves. Each is proven by putting the
pieces back, its crate's tests, and what is named here.

- **A16:** `horde` `with_setup`, with the state probe.
- **A17:** `towers` `run_team_tick`, with the state probe.
- **A18:** `asteroids` `with_balance`, with the state probe.
- **A19:** `breakout` `Game::build`, with the state probe and the goldens.
  Entity creation order stays.
- **A20:** `tumble` `Bridge::new`; the pinned hash proves it.
- **A21:** `towers` `decode`; the save tests and `run-v2.crb`.
- **A22:** `editor` `frame` and `draw`.
- **A23:** `editor` `frame_with_rig`.
- **A24:** `editor` inspector and rig `build`, a commit each.
- **A25:** `options` `menu_kind`.
- **A26:** `towers` `args::parse`.
- **A27:** `viewer` `demo_glb`; its bytes compared before and after.
- **A28:** `tumble` page `draw` and `shard` panel `draw`, a commit each; the
  draw lists compared before and after.

**Renames,** after the cuts. Each is proven by the compiler, the tests and a
grep for the old name in code, comments, `web/` and `docs/`.

- **A29:** `horde`'s constants and `Stats::fire_cooldown`.
- **A30:** `asteroids`' balance keys and `FLASH_LIFE`, with a `Breaking` entry.
  A test shows an old key is refused.
- **A31:** `puppet`'s constants and the sun's `period`, with a `Breaking` entry.
  A test shows an old key is refused.
- **A32:** the constants of `lantern`, `options`, `hud`, `quarry`, `bracket`,
  `sundial` and `editor`, a commit an app.
- **A33:** the fields and locals, a commit an app.

**Idiom.**

- **A34:** the `allow`s.
- **A35:** `painted` into `crcbl-greybox`.
- **A36:** the two `Loopback` methods, then their callers. Each app's tests; the
  one-server-tick assert stays.
- **A37:** the other shared copies, a commit each.

## What breaks silently

- **A dropped test.** A test file left undeclared compiles nothing and fails
  nothing, and the sundial runner still passes on the rest. Only the name
  comparison sees it.
- **A reordered tick.** See "The state probe".
- **`wasm32` items.** A missing import passes every native check.
- **Prose that names a file.** The split files stay, so
  `tools/check-doc-citations.sh` passes while "in `game.rs`" becomes wrong.
  `web/` comments, asset file comments and `docs/plan/sample/` name these files.

## Checks

The frame's checks. In this area as well:

- The golden runners for `horde`, `asteroids`, `breakout` and `sundial` need a
  device; without one they are proven in CI only.
- The browser gates run in `pages.yml`, and `horde`'s threaded gate in `ci.yml`.
- `cargo doc` with `--document-private-items` catches a broken intra-doc link
  after each move.

## Order against other work

- The frame puts this area before Web and CI.
  [The engine splits](file-splits.md) split `engine.rs`, whose macros compile
  only in the apps, and renames `MAX_TICK_RATE` to `MAX_TICK_HZ`, which
  `sandbox`'s `args.rs` uses: both go first.
- The shared-copy slices edit other areas' crates: A35 `crcbl-greybox` and A37's
  `PhysicsSystem` ([library splits](file-splits-libraries.md)), A37's
  `EffectRequest` (the
  [render splits](../rendering.md#what-the-deleted-file-splits-render-plan-left-behind-2026-12-26)),
  and A36's `session.rs` and A37's `lan/lobby.rs` in `crcbl`
  ([the engine splits](file-splits.md)). Each goes after that area's move of the
  file it edits.
- [The library splits](file-splits-libraries.md)' L43 and L44 edit app callers,
  so they wait for this plan's moves. L44's `UiState::interact` has no direct
  caller in an app, but `shard`'s panel reaches it through the drag grid: L44
  goes after A28, so A28's draw lists are compared over one `crcbl-ui`.
- Open editor work in [the backlog](../backlog/README.md) adds to `app.rs` and
  `panel.rs`: A4 and A5 go first, or wait for a slice in flight.
- A feature from `docs/plan/sample/` or a topic plan that edits a file here goes
  after that file's move slice.

## Left alone, and decisions for the owner

Left alone: the files marked "leave", the functions marked "leave", and the
repeats listed as left. Also `sandbox`'s own flag parser, which takes no
`--exec` or `--set` (`docs/backlog/settings-layers-and-confirm-gaps.md`). And
`flappy`, `shard` and `orbit` keep their `Intent` and its bytes in `game.rs`:
each file is under the limit, and a demo's input bytes are read with the tick
that consumes them.

1. **`breach` and `shard` hold the same `draw_ghost`, `to_drag` and
   `from_drag`** for their inventory panels. Move them to `crcbl`, behind the
   `inventory` feature, with the item catalogue (`loadout::catalog`,
   `loot::catalog`) and the refusal colour as arguments? Recommended: yes, after
   the [library splits](file-splits-libraries.md) split the drag grid.
2. **The GPU bundles repeat their shell.** Identical bodies, comments aside:
   `resize` in 17 apps; `destroy`, `set_debug_view` and `apply_video` in 10
   each. A bundle type in `crcbl` holding the context, renderer, UI, pool and
   timers would own them. It is a design change, and it hides part of the frame
   a demo is there to show. Recommended: not in this topic; give it its own plan
   if wanted.
