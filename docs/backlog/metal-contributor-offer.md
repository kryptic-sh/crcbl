# A contributor offers to take the Metal plan

2026-12-26

The author of pull request 102 offers there to pick up the
[Metal plan](../plan/metal.md), with results from an M3 Pro for each change.
[Their comment](https://github.com/kryptic-sh/crcbl/pull/102) asks three things
and has no answer yet:

1. **Is the deferral lifted for this?** Decision 1 of the plan. Lifting it for a
   contributor with a Mac is one of its options, and this is that case.
2. **Who does the file splits?** Nobody has started a Metal one. The owner
   approved them on 2026-12-26 (N7, N8, N11, N13, N15, N23, N25 and N26 in the
   [native GPU splits](../plan/file-splits-native-gpu.md)). They should be one
   side's, since N7 and N8 move most of `device.rs`.
3. **Should their H7 branch wait for N8 and N23?** The plan says so. Landing it
   first is possible if the splits start after it.

Recommendation (not an answer): lift it, give them the splits, and keep H7 after
N8 and N23.

Their B1 run on `6f162f89` (M3 Pro, macOS 26.7.1, Xcode 27.2, Rust 1.98.1)
passed every suite they ran, and for B4 that Mac lists only the `timestamp`
counter set. Not run: `appkit_session`, `run-metal-stage-link.sh`, the grid
floor and the sparks effects by eye. B1 still owes the dated record beside
[the baseline](../metal-local-baseline.md), and B4 its line in the plan; the
figures are in the comment.
