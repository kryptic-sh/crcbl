# Editor: play mode and scene physics gaps

2026-10-01

- Number keys 1–9 send the strip's first nine actions; further ones have no key.
  A despawned tower's pick is not cleared, and a module despawning a scene
  entity leaves its id selectable as "no editable component". Untested: that
  despawn, a despawned body, an offset `position` body, a frame's tick stamp.
- Towers' creeps and towers draw in one grey.
- **Physics on scene components:** no kinematic velocity, no joint component (it
  names another entity by `SceneEntityId`), gravity and solver settings fixed,
  and no sample adopts `Body`.
- **Games keep editable state in ECS systems** (decided 2026-09-16,
  [editor notes](../notes/editor.md)), towers first, each port its own slice:
  not done. Towers' map is a scene read into a `Map` and its simulation a
  `Stage` behind a mutex, as most samples' is, so the editor edits what a game
  loads, not live entities, and the determinism hash, replication and inspector
  do not see that state. Call 1 of [the ECS shape calls](ecs-shape-calls.md)
  bears on how a port reads across systems.
