# Audio occlusion: thickness, moving emitters, own colliders and no ear

2026-10-06

`crcbl_audio::occlusion` and `crcbl::occlusion` are built, with `apps/puppet`'s
two beacons as the consumer; the decisions are in their module docs and
[the simulation notes](../notes/simulation.md).

- **Nobody has listened**: every check is headless.
- **`AcousticMaterial::density` is not read.** A mass-law loss needs a
  thickness, and a ray reports where it enters a collider, not where it leaves:
  a reverse cast from the emitter end, or a query reporting both roots.
- **No sample tracks a moving emitter or replicated occluders**;
  `OcclusionTracker::track` and `follow` are tested in their crates only.
- **The emitter's and the listener's own colliders are not excluded**, so a
  sound raised on an entity with a collider occludes itself. `occlusion_between`
  passes one exclusion per cast and uses it for the walk.
- Puppet has no debug-panel row for occlusion, so the browser gate cannot see
  it, and its `HostedGame::set_bus_gain` is untested.
