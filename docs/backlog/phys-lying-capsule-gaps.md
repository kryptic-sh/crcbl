# Lying capsule: going prone on a slope, and known limits

2026-09-25

EW asked for the lying capsule; the fit check, `move_lying` and `turn_lying`
(`crcbl-phys/src/character/lying.rs`) shipped and EW uses them.

- **Owed: a "settled pose here" query** (the settle run from the pose, without
  the slide). `LyingCapsule::new` is level, so `lying_blocker` refuses a prone
  start facing downhill that a pitched body would fit, and a level body started
  inside the ground is not dug out.
- A stance-fit wrapper for standing up is not owed unless EW asks (it keeps the
  origin over the head and fits itself).
- **The settle is not swept**, so a rail thinner than the body can be passed,
  and a body left inside something is not pushed out (no penetration depth for a
  lying capsule, so `turn_lying` also passes a second wall met while still in
  the first).
- Over an edge the body is a plank that tips in one tick; `turn_lying` pitches
  by the ground contact's plane, so uneven ground stops it. Longer than
  `MAX_TURN_STEPS` covers, the turn's steps exceed a radius.
- `lying_capsule_blocker` names the broadphase's first blocker, and planes are
  not in the query world at all. The fit check and sweep have no `PhysicsSystem`
  or `EntityOverlapQueries` form that returns entities.
- Not verified: no test drives the upright capsule, which has no wall
  flattening, against a rounded edge above its step offset to see whether it
  creeps up it.
