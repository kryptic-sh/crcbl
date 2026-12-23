# glTF import: extensions and attributes not read

2026-10-30

`IMPLEMENTED_EXTENSIONS` in `gltf_import.rs` holds `MSFT_lod` and three material
extensions.

- **`KHR_mesh_quantization` and `EXT_meshopt_compression`**: `check_attribute`
  requires F32 `POSITION` and `NORMAL`, so every gltfpack output fails. P1.
- **`COLOR_0` vertex colours** are not read. P1.
- **`KHR_materials_unlit`** assets render lit. P1.
- **`KHR_lights_punctual`**: a Blender level loses its lights. P2.
- **Specular textures:** `specularTexture` and `specularColorTexture` are warned
  once and ignored; the factors apply. It takes two page kinds, two layer
  columns (the material row is full at `MATERIAL_STRIDE`), import slots and a
  per-fragment fold into `F0` and `F90`.
- **`F90` below one** reaches neither `ssr.slang` (the `Rgba8Unorm` reflectivity
  attachment holds `F0` and roughness) nor `specular_compensation`; only a
  `specularFactor` under one is affected. EW's Mossberg asset was never
  rechecked against the factors.
- Cameras. P3.
- Transmission, clearcoat, volume and sheen are reported unsupported;
  transmission waits on [transparency](../plan/53-transparency.md). P3.

Builds on `gltf_check`'s accessor rules, the integer `TEXCOORD_0` and
`WEIGHTS_0` handling, the reserved `uv1` lanes and the clustered light list.
