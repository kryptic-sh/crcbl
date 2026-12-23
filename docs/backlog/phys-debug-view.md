# Physics debug suite: scrub, query visualiser and missing drawings

2026-08-27

`PhysicsSystem::debug_lines` hands out collider boxes (sleeping and islands told
apart) and contact normals tagged with their impulse and feature, tumble draws
them, and `Ragdoll::debug_lines` draws a ragdoll's bodies, joint axes and limit
arcs. Left:

- No time scrub and no query visualiser, so "no query without a visualiser" is
  not enforced.
- The engine's `debug_draw` hook draws nothing for physics (`DebugCtx` is a unit
  struct).
- Planes, swept paths and the joints and limits outside a ragdoll are not drawn.
