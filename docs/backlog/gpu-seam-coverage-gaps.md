# HAL seam: contracts that are unstated or that no test observes

2026-09-06

- **Rewriting a bind group while its command buffer is still recording** is not
  specified by `Device::update_bind_group`: dx12 lands the change; Metal drops
  it for a flat binding and writes it into a descriptor array's argument buffer
  without declaring the new resource's residency. It cannot be tested until the
  seam picks one.
- The same method documents `Unsupported` for a layout without
  `UPDATE_AFTER_BIND`; Metal and dx12 accept the call. Either the doc or their
  `Support::Yes` is wrong. The pending case the capability is defined around is
  driven by nothing (`vk_e2e`'s update test waits idle first).
- **The initial stencil reference** (a pass that never calls
  `set_stencil_reference`) is unobserved; it needs a second pass in one command
  buffer.
- `Limits::max_draw_indirect_count` is a device fact on Vulkan, the type's
  ceiling on D3D12 and a budget on Metal, so portable sizing from it differs.
- **`BinarySemaphore` has no observable** in a headless suite: it wants a
  windowed exercise or sync validation.
- Two tests are scoped out of the `CRCBL_SEAM_WITHHOLD=all` step
  (`the_parity_report_matches_the_reviewed_divergence_list` and the layout
  ceiling one); whether they could hold on both asks was not examined.
- **The image rules are not held across backends:** `crcbl-mtl`'s `create_image`
  and `crcbl-dx12`'s `check_image` carry their own copy of `ImageDesc::check`,
  take `mip_levels == 0` as one, refuse no mip count past the full chain and
  accept a multisampled image that is not 2D.
  `an_image_of_an_impossible_shape_is_refused` runs only the two rules they
  share with the seam on every backend; consolidating is one slice per deferred
  backend ([the notes](../notes/backends.md)).
- `crcbl-vk`'s refusal of a mesh pipeline on a device without `MESH_SHADER` is
  run on no device: the seam suite leaves `MeshShading` unexercised.
- The null surface's `current_extent` is always `None`. The engine only logs a
  disagreement with the shell's size, so it waits for something that branches.
