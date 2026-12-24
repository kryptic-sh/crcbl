# The mesh path costs more than IndirectCount on an RX 7900 XTX

2026-10-28

Lantern and the sandbox's stress grids are slower on the mesh path on Vulkan,
level or slower on D3D12, mostly in the depth-only passes. The figures, what was
tried and declined, and the reading so far are in
[the rendering notes](../notes/rendering.md) (_The mesh path against
IndirectCount_).

- On Vulkan the task stage is the cost; on D3D12 it pays.
- **Not tried:** finding where the task stage's time goes (the
  [profiler](../plan/60-profiler.md) was asked for over this), and fewer task
  calls per frame than one per partition per pass.
- Dropping the task stage is no general answer: without it `meshMain` draws
  every level of a cluster DAG.
- **The mesh path's depth passes have no depth-only geometry**: there is no
  depth-only mesh entry. The raster arm's `depthVertexMain` reads 0.073 to 0.074
  ms for the depth prepass on an RX 7900 XTX, the same as `vertexMain` (144
  dunes patches, 640x480), wins about 13% on lavapipe, and is unmeasured in a
  browser (not re-measured since 2026-08-31). A duration threshold on the price
  test was declined.
