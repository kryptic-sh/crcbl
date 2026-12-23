# Contact solver and rigid bodies: left from rungs 0 and 1

2026-09-17

- Contacts are opt-in (`PhysicsSystem::with_contacts`); `new` steps without
  them. Making them the default changes older samples' behaviour and hashes; not
  decided.
- A browser build reports no stage times (`Instant` panics on wasm32), so
  tumble's page times the whole frame from JS. A `performance.now` import
  through the web shell is not decided.
- The rotation cap per substep exists only with contacts.
- Costs seen on a settled 1000-ball pit: 0.022 ms broadphase, 1.153 ms narrow,
  2.466 ms solver; pairs outnumber contacts about 4:1 through fat bounds, and
  spheres run the gyroscopic Newton iterations their isotropic inertia does not
  need.
- `KineticContact` has one global impulse threshold and no collider id; centre
  of mass away from the body origin is not modelled.
- Overlap seen in tumble: a settled pile sinks 7 mm (contact spring compliance),
  spinning pills reach 2.6 cm peak within a tick, the wall's fixtures sit 3–5 mm
  deep.
- Not verified: the shape, broadphase, softness and manifold unit tests (but the
  box pair's) were never sabotaged.
