# Puppet: rig weights, the camera and what no check reads

2026-10-06

The [puppet](../plan/sample/puppet.md) sample plan carries the unbuilt
milestones. Beyond it:

- **Skin weights are all 1:** `rig::box_part` binds each vertex to one joint, so
  the shader's four-slot blend runs at one slot. Rings up each limb need
  greybox's private `MeshBuilder`.
- **Nothing asserts the palette reaches the pixels:** the browser checks read
  `[POSE]`, computed on the CPU, and puppet has no golden. A golden frame, or a
  check that the render-graph dump names the `skinning` pass, would.
- **The camera only pulls its boom in:** the
  [player kit](../plan/player-kit.md)'s damped follow, recentre, zoom tiers, aim
  mode and player fade are not built.
- `MoveOutcome::hit_ceiling` is never true: nothing on the map is low enough.
