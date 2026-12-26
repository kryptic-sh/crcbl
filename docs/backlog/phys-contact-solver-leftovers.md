# Contact solver and rigid bodies: left from rungs 0 to 5

2026-09-17

Decisions are in [the simulation notes](../simulation.md) (the
[contact solver](../simulation.md#what-the-deleted-contact-solver-plan-left-behind-2026-09-24)
record); `contact/mod.rs`'s "What is not done yet" is the code's list.

- Contacts are opt-in (`PhysicsSystem::with_contacts`); defaulting them changes
  older samples' hashes, not decided. The substep rotation cap exists only then.
- A browser build reports no stage times (`Instant` panics on wasm32); a
  `performance.now` import is not decided.
- A settled 1000-ball pit: 0.022 ms broadphase, 1.153 ms narrow, 2.466 ms
  solver; pairs outnumber contacts about 4:1 through fat bounds; spheres run
  gyroscopic Newton iterations they do not need.
- `KineticContact`: one global impulse threshold, no collider id, one event per
  part pair (EW's impact audio may want one per body pair). Centre of mass away
  from the origin is not modelled.
- **Hulls (rung 2):** no hull collider, Minkowski-face edge test or GJK.
- **Sleep:** sleeping contacts are still visited (about 96 µs a tick for the pit
  at rest), `disturb` walks every contact, no per-body thresholds, a stack
  sleeps before it is still, islands are not hashed, restored bodies sleep as
  separate islands (`put_to_sleep`'s docs). Untested: `set_material` on a
  sleeper itself, a kinematic teleported onto a sleeper.
- **Compounds:** no contact reduction across a pair (4 points per part pair,
  `MAX_PARTS`); compound triggers, turned parts, spheres and waking a compound's
  neighbours on `set_transform` or `remove_collider` untested.
- **Query layers** filter queries only, are not in `hash_state` or `replicate`,
  and `EntityOverlapQueries` has no capsule sweep or penetration query.
- **Rung 5:** no six-degree-of-freedom joint, spherical spring or distance
  spring range; no `FixNormal` or contact reduction across mesh triangles; no
  triangle indices in hits; kinematic meshes untested. An 800 kg anvil on 5 kg
  planks stretches hinges up to 8 cm. Untested: bodies colliding again after a
  joint breaks, a kinematic body against a group with substeps.
- **Rung 4:** dynamic pairs are swept only with a bullet; running out of
  `MAX_ADVANCES` stops the body; the sweep follows the chord; one-point twist;
  no Bullets golden.
- Overlap seen in tumble: a settled pile sinks 7 mm, pills reach 2.6 cm within a
  tick, wall fixtures sit 3–5 mm deep.
- The shape, broadphase, softness and manifold unit tests (but the box pair's)
  were never sabotaged.
