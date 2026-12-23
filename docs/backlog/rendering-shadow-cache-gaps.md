# Shadow cache: what is unmeasured or unguarded

2026-09-28

- **Static caching within a group, decided 2026-09-25, not built:** a `STATIC`
  bit in `GpuInstance::flags` (bit 18 is free), one `visible` list partitioned
  from both ends by two counters, and the statics' depth kept in a second atlas
  and copied under the dynamic casters. Built when a scene's shadow pass is
  shown to be bound by redrawing unmoved casters, not before. Probe first
  whether `crcbl-webgpu` can copy into a `D32Float` texture.
- A moved instance costs two redraws: settling `previous_transform` the next
  frame is a write the pool's revision cannot tell from a move.
- CI prints the shadow pass's cost on lavapipe and WARP; Metal reports no
  timestamps and no browser has timed it. The host cost of the footprint tests
  (a `table_entries` decode and an AABB test per written element per group) is
  unpriced.
- `the_depth_pass_reads_no_field_the_shadow_cache_record_zeroes` sees only a
  read that changes its scene's atlas (moving `camera_position` 3 units changed
  no texel), so a depth-path read of a colour-only field that does not affect
  the fixture passes.

Declined options are in [the rendering notes](../notes/rendering.md).
