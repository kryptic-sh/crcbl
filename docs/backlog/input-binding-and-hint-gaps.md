# Input: patterns, binding assets and control hints

2026-10-03

Rules are in [the simulation notes](../simulation.md)
([input](../simulation.md#what-the-deleted-input-plan-left-behind-2026-09-24))
and the module docs of `patterns.rs`, `binding_asset.rs` and `hint.rs`.

- A pattern that emits nothing has no edge in `InputTickState`, and a repeat
  schedule cannot emit, so `to_ron` refuses a map with `set_repeat` (any map
  with the `ui` context). Adding `Repeat` without a name would break
  every-pattern-emits; open.
- `from_ron` builds a fresh map only, no sample has a `--bindings` flag, only
  horde uses an asset (and it binds no pad or pattern), and a record refusal
  points at its end.
- **Hints:** the engine gives labels, not art. Not built: localised labels,
  layout-aware key labels (AZERTY's Z prints `W`), DualShock 4 versus DualSense,
  per-player hints. Horde's menu buttons press real keys, so a pad confirm makes
  the hint read the keyboard. The family tables are from published layouts.
- Untested: suppression with one pad resting and another not, through `PadDpad`
  or `ScrollChord`, or a suppressed stick after `release_gamepads`; horde's new
  pad controls by hand.
- **`HostedGame` hands no `Modifiers`** to `key_event`, `button_event` or
  `wheel_event`, though the shell's events carry them. Nothing binds one yet;
  change all three at once, or give a `Loop::modifiers()` for held state.
- **A game cannot ask whether the pointer lock it requested was granted.**
  Breach infers it from a motion with no position; a hook would answer. Revisit
  with aim-down-sights.
