# Physics against its plan: what is not built or proven

2026-09-15

The rules are in [the simulation notes](../simulation.md) (_What the deleted
physics plan left behind_).

- The 120 to 240 Hz substeps are not the engine's: `PhysicsSystem::tick` steps
  once, and only `apps/orbit` (`SUBSTEPS`) or the contact solver substeps.
- Breakout's contact normal response is game code, against sample rule 9.
- **No bubbles or sector streaming:** sleep is built, one BVH, no bubbles, and
  no observer-anchored live or on-rails predicate. Horde's sleeping column and
  galaxy claims wait on it.
- **No heightfield collider.** A 256x256 grid as a triangle mesh is 131,072
  triangles: 65 ms to build, 58 ms to register. Navigation, ballistics, the
  bullet criterion and orbit's landing want it.
- **Bullets at design speeds are untested:** the design is 10 km/s against a 1
  cm wall and 500 m/s for a vehicle; `bullets.rs` launches at `LAUNCH_SPEED`,
  far below both.
- **The character controller has not walked an authored map with slopes**
  (towers' field is flat, plots must be at y = 0).
- `crcbl sim` registers no `PhysicsSystem`, so its `--threads` determinism test
  hashes no physics, and `parse_sim` refuses a scene and `--input`. The replay
  regression and the [prediction and lag compensation](../plan/prediction.md)
  plan's rollback need "same input script, same hash".
- **The query BVH still refits only.** Decided 2026-09-06: fattened AABBs with
  reinsert on exit, the margin swept with `crcbl bench --scenario phys`. The
  rebuild backstop is built (`BROADPHASE_REBUILD_COST_RATIO`); the first half is
  not ([the figures](../simulation.md)).
- **No engine batch query, and its trigger has fired:** it was to be extracted
  when a second consumer arrived, and `apps/sandbox/src/stress/simulation.rs`
  now repeats horde's pattern (thread-local scratch, `overlap_queries`,
  `par_for`). The `phys` bench measures one thread, so there is nothing to
  compare a parallel adoption with.
- **Character controller:** a step-up may land touching the riser; it does not
  ride moving geometry; more than two planes stop it dead. It was not profiled,
  run at scale or checked across targets. `PhysicsSystem` has no entity-level
  capsule sweep.
- **No per-entity force provider:** a provider acts on every body, so a game
  calls each force's `world_force` by hand every tick. The trigger recorded for
  changing that, a fourth force with a `world_force`, has fired (`ThrustForce`,
  `DampingForce`, `DragForce`, `AtmosphericDrag`).
