# Replay: playback, the subverbs and the viewers are unbuilt

2026-09-24

The [replay](../plan/replay.md) plan is the design, and its 2026-07-27
correction binds: a tick-linear delta chain plus keyframes, a delta-apply path
that accepts previous-tick baselines from P2, and migration as a whole-file
transcode.

- The `.crpl` container is flat: no keyframes, seek index, deltas, marker or POV
  track. `ReplayWriter` and `CrashRing` have no production caller, nothing
  installs the ring on a panic and no CI job attaches one.
- `crcbl replay` has no `verify` (needs a game's host), `dump`, `diff` or `clip`
  (needs the keyframe index).
- No record toggle in the console or UI and no auto-record (`--record` starts a
  recording at launch only), no time scrub debugger, replay browser with a
  marker seek bar and speeds, or live spectating as a delayed relay (a spectator
  is one more peer; a POV keys on the `PlayerId` each join names).
- Testing owes seek equal to linear playback and `verify` catching seeded
  nondeterminism at the right tick.
