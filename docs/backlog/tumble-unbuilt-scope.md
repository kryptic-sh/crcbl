# Tumble: the rooms and checks not built

2026-09-25

`apps/tumble` has milestones 2, 3, 5, 6 and 7, and 4 but for the Galton board
([samples notes](../notes/samples.md)).

- **Wind tunnel** (spheres under a drag provider) and **Galton board** (balls
  through pegs into bins, the histogram against the binomial curve).
- **No golden frame per scene** (tumble has no tests directory); the native hash
  test and the browser gate prove the simulation, not the picture.
- **Milestone 8, "Pit":** endless spawning and despawn past a shown radius,
  spawn and despawn rates, thread-count and SIMD hash checks, and the most live
  bodies held inside a 60 Hz tick, natively and in the browser; waits on contact
  solver rung 6. The base-100 pyramid benchmark figure was never recorded.
- **Milestone 9, "Pool and gale"** (needs buoyancy and wind force providers) and
  **scope item 10, "Replay"** (a pile recorded and replayed with both hashes;
  tumble runs no `Host`, which is what records, so the loopback below comes
  first).
- The `D` debug view was never looked at and no gate presses it; contact
  impulses are not drawn; hint lines name only keys `1` to `6`; the page has no
  HTML controls (scene, spawn rate, body cap, debug view).
- **Sample rule 2 is unmet:** no `InMemoryTransport` or `GameModule`, and no
  exemption written. Either the loopback or an argued exemption is owed.
- No scene exercises `crcbl_core::trig` (bodies turn by the Cayley rotation), so
  tumble's hash does not cover it.
- Not verified: every rung's counters reach the headless summary; tumble's
  browser gates ran only on a hardware adapter.
