# Seam decisions not built: usage, format features and clears

2026-09-06

All decided 2026-09-06; the measurements and arguments of the first two are in
[the backends notes](../notes/backends.md) (_The seam's two attachment usages_
and _How a caller asks whether a format is usable_).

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
