# Breach: no sound, forcing flag, player body or native mouse-look run

2026-08-26

Both of milestone 0's maps ship; the [breach](../plan/sample/breach.md) sample
plan lists the unbuilt goldens, browser budget, viewmodel and weapon kit.

- **No sound at all** (sample rule 8). A shot, a hit on steel and a falling
  plate are a small cue set, and a bot shooting from behind is the one cue the
  picture cannot give.
- **No flag holds a render path down** (sample rule 12); only the browser
  exercises the fallbacks. `apps/quarry`'s `Forced` is the shape.
- **The player has no collider**, so bots walk through them; shard's character
  is the same, so a foe walks through it. The blocker is gone:
  `PhysicsWorld::cast_ray_excluding` exists. Work: a capsule per player,
  excluded from the pistol, the cleave and the sighting rays.
- **No native windowed run drives mouse look.** The browser gate does;
  `run-samples-windowed.sh` sends no input. A run through one of `crcbl-shell`'s
  input-synthesising harnesses that asserts the yaw moved would close it.
