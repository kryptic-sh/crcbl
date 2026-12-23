# VRAM: candidates, none measured

2026-09-15

[Parked](perf-review-parked.md). There is no memory accounting: a `crcbl-vk`
counter of allocation count and bytes per `MemoryLocation` with top labels,
reported after `with_scene` and after the first steady frame, comes first and
verifies the rest.

- `lod group state` strides by every DAG group in the scene (`group_stride` in
  `draw_gen.rs`); stride by the largest mesh's count. Log a real stride first.
- Every light slot's `DrawGen` is built whether or not a light is shadowed.
- One `vkAllocateMemory` per resource: the suballocator is in `docs/backlog.md`
  (_The Vulkan suballocator is still owed_). Beyond that text: large
  host-visible buffers fill the 256 MiB BAR heap first; use dedicated
  allocations for large ones, one mapping per host-visible block and returns
  through the deletion queue. D3D12 and Metal have the same shape.
- `motion` and `reflectivity` are allocated when nothing reads them (7.9 MiB
  each at 1080p); transients alias only identical descriptions.
- The shadow atlas is `D32Float` (36 MiB at 3072²; `D16Unorm` halves it, with
  bias retuning).
- Cluster data and draw tables are `HostUpload`, and each one-shot staging
  buffer is its own allocation.

Considered and declined: sharing GPU frame buffers across frames in flight
([rendering notes](../notes/rendering.md)).
