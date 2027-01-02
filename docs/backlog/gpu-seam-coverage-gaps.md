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
- **The image rules are not held across backends:** `crcbl-dx12`'s `check_image`
  carries its own copy of `ImageDesc::check`, takes `mip_levels == 0` as one,
  refuses no mip count past the full chain and accepts a multisampled image that
  is not 2D. `an_image_of_an_impossible_shape_is_refused` runs only the two
  rules `crcbl-dx12` shares with the seam on every backend; consolidating
  `crcbl-dx12` is one slice ([the notes](../backends.md)). `crcbl-dx12`'s view
  creation clamps an over-long mip or layer count the seam refuses (refusing is
  right; delete its `resolve_count`).
- **`ImageViewDesc::check` never reads `view_type`:** a `Cube` view of a
  single-layer image or a `D3` view of a `D2` image passes the format and
  subresource-range checks and reaches
  `MTLTexture::newTextureViewWithPixelFormat:textureType:levels:slices:`, where
  Metal raises. Fixing it takes passing the image's `ImageType` into
  `ImageViewDesc::check` and validating `view_type` against `image_type` and the
  view's resolved layer count (`range.layer_count`, with `ALL` taken from
  `base_layer` on, as `check` already computes it), not the image's slice count:
  `Cube` needing `D2` and 6 layers, `CubeArray` a multiple of 6, `D3` needing
  `D3`, `D1` needing `D1`.
- **`ImageDesc::check` permits mipmapped `D1` images:** it bounds `mip_levels`
  with `full_mip_levels`, which allows `mip_levels > 1` on `ImageType::D1` (for
  example 3 for width 4), while Metal has no mipmapped 1D textures. Decide
  whether the seam refuses `D1` with `mip_levels > 1` everywhere or `crcbl-mtl`
  refuses it in `check_image` with a test.
- `crcbl-dx12` bounds no binding against `max_uniform_buffer_range` or
  `max_storage_buffer_range` (null, vk and webgpu check it, and test it). No
  seam-suite case binds past either limit, so nothing asks D3D12.
- **Swapchain obligations on one backend:** the surface's deferred driver object
  is tested only on Vulkan (`crcbl-mtl` argues it has none); no D3D12 test asks
  past the 2D ceiling for the clamp-and-report; and nothing asserts that the
  recorded render area is `AcquiredFrame::extent` (the null backend's
  `clamp_acquired_extent_to` is ready for it).
- `SampledImage` cannot say an integer texture or a multisampled source
  (`SampleType`'s doc); no consumer asks.
- Nothing below the seam checks a bind-group layout's stage visibility against
  the shader bound to it; a Vulkan validation run or a browser does.
- `crcbl-vk` has no unit test of `ImageViewDesc::check` at its own call site.
- **Never audited:** the obligations in the `Limits` field docs, the
  resource-state rules of `command.rs` (enforceable only at `finish`),
  `shader.rs`' stage rules, `pipeline.rs`' push-constant and target-format
  rules, and how the WebGPU encoder and replayer split enforcement.
- `crcbl-vk`'s refusal of a mesh pipeline on a device without `MESH_SHADER` is
  run on no device: the seam suite leaves `MeshShading` and `TaskShaderStage`
  unexercised. Exercising their refusal half needs no shader artifact, since the
  grant check comes before any handle lookup.
- `Device::create_sampler` and `Device::create_graphics_pipeline` in `crcbl-hal`
  do not list `Unsupported` under `# Errors`, though backends answer it for
  anisotropy, wireframe and depth clamp that were not granted.
- `docs/samples.md` still calls `MeshShading` "`Unwritten` on dx12", which
  `crcbl-dx12` has since built.
- The null surface's `current_extent` is always `None`. The engine only logs a
  disagreement with the shell's size, so it waits for something that branches.
- **No RenderDoc capture has been looked at, nor a PIX or Xcode one:** every
  object and pass carries a debug label and `Features::DEBUG_MARKERS` is
  requested, and nobody has checked by hand what a capture shows.
- **No seam case holds the writable-storage host-memory refusal for all native
  backends:** each backend has only its own test.
