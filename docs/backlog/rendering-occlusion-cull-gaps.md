# Occlusion culling: what is unbuilt or unpriced

2026-09-27

Off by default and set per scene ([rendering notes](../notes/rendering.md)).

- **Per-cluster occlusion** in `mesh_cluster.slang`'s amplification stage (and
  in the cull compute pass on the indirect paths) is not built; the mesh-shader
  path culls whole instances only.
- CPU record and submit cost more with it on (1.382 against 1.153 ms on radv
  with validation), and neither is priced on shard or in a browser.
- Its draw regions take VRAM: 1,709,036 to 4,397,628 bytes of generator buffers
  a frame in flight at 17,219 instances and 938 buckets, and a seven times
  larger host-side draw-constants buffer.
- Compact late-phase candidate lists and a fused pyramid build were not tried.
- The small-feature goldens check guards only scenes with small instances
  (`occluders`).
