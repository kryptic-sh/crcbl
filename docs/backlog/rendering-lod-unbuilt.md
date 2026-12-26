# LOD: what is designed and not built

2026-08-12

The locked rules are in [the rendering notes](../rendering.md) (the
[LOD](../rendering.md#what-the-deleted-lod-plan-left-behind-2026-09-24) record).

- **Hand-authored levels are resolved and never drawn.** `resolve_lod` and
  `crcbl lod stats` report each level's `LodOrigin`; `Geometry` is `Flat` or
  `Dag`, and nothing uploads a hand level. It needs a per-instance level table
  (each level its own range and an error measured against LOD0, since no quadric
  made it), selected by `MeshLevels::select` with its hysteresis; a generated
  chain keeps the per-cluster descent. The shape is a proposal.
- **The ~2 px triangle floor** (decided 2026-08-30): no level whose triangles
  fall below about two pixels is selected, whatever budget is asked. The DAG
  carries an error per group, not a triangle size, so a size per group or
  cluster is needed. Tessellation (the [tessellation](../plan/tessellation.md)
  plan) rests on the same floor.
- **A quality-setting bias** that scales both budgets by one positive constant
  (never reaching a collider or the tick hash); the `lod_bias` key has
  [no reader](rendering-quality-preset-rows.md).
- Per-level instance and triangle counts in the stats panel, a per-asset LOD
  panel (viewer, then editor), and `crcbl lod preview`, which is refused: no
  `Scene` can draw an imported mesh.
- `crcbl lod stats` reports only nodes the scene draws; `gen` writes one DAG a
  file.
- **The far ranges and the bake cache:** a cache keyed by content hash
  (generation is deterministic), HLOD proxies per sector, impostors and a
  dithered crossfade, each a bake output or a pass of its own. No imported
  mesh's DAG is baked into a shipped asset; the one cooked artifact is the dunes
  patch, checked on Linux x86_64 only.
- `MSFT_lod` on materials is not read, on purpose; a multi-primitive mesh
  resolves (chain depth is the shallowest) and no fixture has more than one.
