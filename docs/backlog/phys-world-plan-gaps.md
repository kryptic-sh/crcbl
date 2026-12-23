# Physics against its plan: what is not built or proven

2026-09-15

The rules are in [the simulation notes](../notes/simulation.md) (_What the
deleted 05-physics plan left behind_).

- The 120 to 240 Hz substeps are not the engine's: `PhysicsSystem::tick` steps
  once, and only `apps/orbit` (`SUBSTEPS`) or the contact solver substeps.
- Breakout's contact normal response is game code, against sample rule 9.
- **No bubbles or sector streaming:** sleep is built, one BVH, no bubble or
  sector types, and no observer-anchored live or on-rails predicate. Horde's
  sleeping column and galaxy claims wait on it.
- **No heightfield collider.** A 256x256 grid as a triangle mesh is 131,072
  triangles: 65 ms to build, 58 ms to register. Navigation, ballistics, the
  bullet criterion and orbit's landing want it.
- **Bullets at design speeds are untested:** the design is 10 km/s against a 1
  cm wall and 500 m/s for a vehicle; `bullets.rs` tests 60 and 300 m/s.
- **The character controller has not walked an authored map with slopes**
  (towers' field is flat, plots must be at y = 0).
- `crcbl sim` registers no `PhysicsSystem`, so its `--threads` determinism test
  hashes no physics, and `parse_sim` refuses a scene and `--input`. The replay
  regression and [plan 26](../plan/26-prediction.md)'s rollback need "same input
  script, same hash".
