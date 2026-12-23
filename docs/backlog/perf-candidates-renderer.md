# Renderer preparation: unpriced candidates

2026-09-17

[Parked](perf-review-parked.md). All in `crcbl-render` unless said.

- **Skinning:** `Skinning::begin_frame` builds fresh palette and plan vectors,
  and `add_pass` a dispatch vector (16 ranges prepared in about 0.045 ms p50 on
  null, before bindings were uploaded only on change). A partial upload must
  still dispatch nothing. The binding read is
  [its own item](skinning-retained-bindings.md).
- **Probe updater:** `punctual_faces`, the producer rows and
  `ProbeGather::begin_frame` build owned vectors when the updater runs.
- **Shadow matrices:** `slot_matrices` in `forward/frame_prepare.rs` collects
  owned `Mat4` runs that could be borrowed.
- **Render graph `assign`** scans physical slots linearly: 1024 transient
  buffers of distinct sizes compiled in 0.360 ms p50.
- **`SpriteRenderer::begin_frame`** builds fresh instance, batch and constant
  vectors (0.03 ms at 4096 sprites).
- **Water and grass preparation:** `WaterBodies::frame` clones draw ranges, and
  `GenGroup::build` builds a handle vector before testing for unchanged
  bindings.
- **Water meshing** allocates per clipped grid cell and re-meshes every body on
  a medium change.
- **`ClusterPool::new`** clones each mesh's clusters at scene construction.
