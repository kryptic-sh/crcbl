# `ViewLighting::Fixed`: what it depends on and lacks

2026-09-25

Added for EW's inventory icons (`crcbl-render/src/forward/view.rs`).

- **An icon's specular sheen comes from the reflection pass** (`ssr.slang`'s
  fallback), so a view or frame without `RenderEffects::REFLECTIONS` loses it
  and the icon depends on the quality tier. A constant specular term in
  `mesh.slang` would remove that. Decided 2026-09-25: no shader change until a
  tier without reflections ships.
- The lighting is fixed at `create_view`: there is no setter, since the zeroed
  probe table is bound when the view's groups are built.
- Local lights are declined; a rig of several would be a `Fixed` carrying rows,
  built when an icon needs rim light.
- Water and grass under a fixed view are checked on the null backend only. Four
  bindings still name the frame's volumetric block, sky-view LUT, probe
  visibility map and shadow atlas and are only unread, so a shader change that
  read one unconditionally would let the frame's light into an icon.
