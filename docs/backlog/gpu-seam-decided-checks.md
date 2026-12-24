# Seam decisions not built: usage, formats, clears, access and acquire

2026-09-06

All decided 2026-09-06; the arguments are in
[the backends notes](../notes/backends.md).

- **`ImageDesc::check`** (`crcbl-hal/src/resource.rs`) refuses a depth format
  with `ImageUsage::COLOR_ATTACHMENT`, and a colour format with
  `DEPTH_STENCIL_ATTACHMENT`, as `InvalidDescriptor`; name it in the seam's doc
  and extend `a_created_image_is_one_the_device_can_serve`.
- **`DeviceCaps::format_features(Format) -> FormatFeatures`** (sampled,
  filterable, storage, colour, depth, blend) with its backend arms, and the seam
  suite's raster fixture negotiating through it instead of trying depth formats
  in turn.
- **`render_area` scissors, and `LoadOp::Clear` clears the whole attachment** on
  every backend, as Metal and WebGPU cannot do otherwise. Say so in
  `RenderPassDesc` and `LoadOp::Clear`, narrow `crcbl-vk` and `crcbl-dx12`,
  which clear the render area only, and re-verify vk, dx12 and Metal
  ([the options](../notes/backends.md)).
- **`Format` and `Format::ALL` from one `macro_rules!`**, the next time a
  variant is added: a variant appended to the enum and not the list goes unseen
  today. No proc-macro dependency.
- **`StorageAccess { Read, Write, ReadWrite }`** replaces
  `BindingKind::StorageImage`'s `read_only`, and `crcbl-webgpu` refuses
  `ReadWrite` outside WebGPU's read-write formats. It lands with the first
  storage-image consumer; no shader declares one today.
- **An acquire is not exclusive:** say so on the seam, make `crcbl-vk`'s single
  `entry.acquired` slot model the ring, and have `hal_seam_e2e` acquire twice.
- **A recording that names a swapchain view** is left holding a destroyed view
  if `reconfigure_swapchain` or `destroy_swapchain` runs before it is submitted
  (read from `crcbl-vk`'s `retire_swapchain`, not reproduced). Refuse it: return
  an error naming the command buffer, and test acquire, record, reconfigure.
