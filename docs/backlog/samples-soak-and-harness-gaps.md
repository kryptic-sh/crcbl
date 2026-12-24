# Samples: soaks, a stale-handle session and holes in tests

2026-08-27

Breakout's and asteroids' plans are deleted; their rules are in
[the samples notes](../notes/samples.md).

- **The 10-minute soak was never run** (breakout: no leak, drift or crash;
  asteroids: entity and pool counts back to baseline between waves). No harness
  in `tools/` runs a sample that long and reports memory and tick drift; it
  would serve every demo. The miniature is
  `hundreds_of_spawns_and_deaths_leak_nothing`.
- **Asteroids' "no stale-handle panics" session** wants an entity inspector over
  live entities, selecting rocks as they split and bullets as they expire. The
  [sandbox's selection](ui-debug-tools-gaps.md) is the only one; asteroids would
  be the second consumer that moves it into `crcbl`.
- **A demo's beat test holds its constant, not its use:** a heartbeat line
  switched back to a literal period passes `assert_browser_gate_beat`. Counting
  beats over a run of known length closes it.
- **Breakout's editor round trip stops at the file:** no test edits a brick with
  `EditCommand::SetProperty`, saves, and has `crcbl_breakout::Board::load` read
  the move (`apps/editor/tests/vocabularies.rs`).
- Breakout's determinism test catches a divergence big enough to change which
  brick is hit, not float-level nondeterminism.
- **No sample golden notices motion at the wrong rate:** each catches a stopped
  simulation only. It needs a scripted-input path into gameplay, which only
  horde's `--prefill` has.
- `SampleRun::simulation_advanced` is `true` at every caller. Drop the flag if
  no sample without a simulated tick count is expected.
- No device clamps a lantern effect, so the pause menu's `unavailable` row is
  covered by a constructed device set only.
- Hud's page was never looked at at a real size (not checked since 2026-09-24).
- **The windowed sample gate** (`run-samples-windowed.sh`) runs vk under Xvfb
  once: no fullscreen or F11, no window manager, no null backend, and none of
  the viewer's features. Nobody has looked at a scaffolded game's window (not
  checked since 2026-08-22).
