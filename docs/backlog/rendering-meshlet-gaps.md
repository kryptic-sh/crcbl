# Meshlet builder and mesh path: what is not done

2026-08-11

The decisions are in [the tooling notes](../notes/tooling.md) (the meshlet
record).

- **No spatial pre-sort:** the walk follows index order, so an incoherent mesh
  gets loose spheres and wide cones that cull almost nothing. Decided
  2026-09-06: `meshopt` once the meshlet path has a producer, which
  `gltf_render` now is; the dependency is [a call](dependency-calls.md).
- **No padding of `MeshletBuild::triangles`:** a cluster closed early by the
  vertex bound leaves the next run off a four-byte boundary.
- Determinism is checked in one process, and for the cooked dunes DAG on Linux
  x86_64 (`cook-clusters --check`); no other platform regenerates it.
- The bounds are compile-time constants, so a lower `maxMeshOutputPrimitives`
  cannot be honoured; the bounding sphere is the AABB midpoint and the furthest
  vertex, not minimal (Ritter or Welzl).
- The cluster buffers are host-upload, written once; streaming from a bake cache
  would want device-local.
- The cluster count is one total per frame, not per bucket; the tests attribute
  it by drawing with and without the open box.
