# Samples: missing goldens and determinism scripts, rule exemptions

2026-08-10

- **No golden frame:** `bracket`, `options` and `orbit` (no `tests/` directory),
  and `sandbox` and `towers` (tests, no golden). The others without one file it
  in their own items.
- **No script file drives a determinism check:** `crcbl sim` takes `--seed`
  only. Several samples replay a script built in the test (asteroids, horde and
  hud: `the_same_script_replays_bit_identically`); `alcove`, `options`, `tide`
  and `tumble` have no replay test found by name.
- **Exemptions the rules do not name**
  ([rules](../notes/samples.md#rules-every-sample-inherits)): rule 8 (sound)
  says nothing of `hud`, which has no positional event and is the precedent
  `lantern`'s exemption cites; rule 12 (every path) against `hud`, which asks
  for no `GPU_DRIVEN` because it builds no renderer. Record both as exemptions,
  as rule 11 does.
- Rule 12's lower paths: the golden tests of `lantern`, `quarry` and `shard`
  draw a path below the runner's; no other sample's golden tests name a
  `GeometryPath`, and no CI job passes `--force-geometry` or `--force-binding`.
- No test reads a debug row's value on `lantern`: its `metal` row could go stale
  against the shader again. Assert a keyword, not the whole string.
- `EffectOverride::force(.., None)` (release a row to "auto") has only unit
  tests as callers.
