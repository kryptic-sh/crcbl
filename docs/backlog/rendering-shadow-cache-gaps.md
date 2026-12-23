# Shadow cache: what is unmeasured or unguarded

2026-09-28

- Unmeasured on D3D12, Metal, WebGPU and lavapipe, and the host cost of the
  footprint tests (a `table_entries` decode and an AABB test per written element
  per group) is unpriced.
- `the_depth_pass_reads_no_field_the_shadow_cache_record_zeroes` sees only a
  read that changes its scene's atlas (moving `camera_position` 3 units changed
  no texel), so a depth-path read of a colour-only field that does not affect
  the fixture passes.

Declined options are in [the rendering notes](../notes/rendering.md).
