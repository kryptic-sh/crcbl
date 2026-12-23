# Camera-relative rendering is not executed

2026-08-27

`WorldPos::relative_to` has no caller outside `crcbl-core`.
`GpuInstance::sector` is reserved and nothing reads it: `mesh.slang`,
`mesh_cluster.slang` and `cull.slang` have no sector offset table, and cull
AABBs would need the same space. Orbit subtracts `delta(ORIGIN)` instead. This
blocks large worlds and 3D orbit. The design is in
[rendering notes](../notes/rendering.md) (the sector offset table).
