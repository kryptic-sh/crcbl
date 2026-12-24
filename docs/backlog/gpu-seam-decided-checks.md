# Seam checks decided and not built: attachment usage and format features

2026-09-06

Both decided 2026-09-06; the measurements and arguments are in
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
