# Physics against its plan: substeps and `crcbl sim`

2026-09-15

The rules are in [the simulation notes](../notes/simulation.md) (_What the
deleted 05-physics plan left behind_).

- The 120 to 240 Hz substeps are not the engine's: `PhysicsSystem::tick` steps
  once, and only `apps/orbit` (`SUBSTEPS`) or the contact solver substeps.
- Breakout's contact normal response is game code, against sample rule 9.
- `crcbl sim` registers no `PhysicsSystem`, so its `--threads` determinism test
  hashes no physics.
