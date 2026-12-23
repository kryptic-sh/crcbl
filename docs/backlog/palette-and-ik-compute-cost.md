# Palette and IK cost after the incremental compute

2026-11-01

EW's callgrind had `Palette::compute` at 38.5% of a tick; it now recomposes only
changed joints and descendants. Left:

- **Waits on EW: let IK read the palette's globals.** `ik::global` multiplies
  from the joint up and the palette from the root down, so they differ in the
  last bits. Switching removes most of `ik::global`'s cost (6.1k of 14.5k
  instructions per `solve_two_bone`) and shifts IK output by ulps, so EW's exact
  state dumps would need re-recording.
- **A globals-only compute:** the inverse-bind multiply is about 3.35k of a
  12.5k all-changed compute. Needs an API where stale skinning matrices cannot
  be read.
- An all-changed compute is about 6% dearer from the copy and compare; no
  cheaper bit-identical one was found.
- A scratch palette shared across skeletons recomposes everything each switch;
  whether EW's rig does that is unchecked.

Speed-ups tried or not taken: [simulation notes](../notes/simulation.md).
