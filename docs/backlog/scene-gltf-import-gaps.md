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

- **`data:` URI buffers and images** are refused, which is Blender's "glTF
  Embedded" export. Decided 2026-09-06: the `base64` crate, with the decoded
  length bounded before allocation. P1.
- Sparse accessors and `KHR_texture_transform`.
- `gltf` 1.4.1 panics on some malformed input, which `gltf_check` works around;
  not reported upstream (details in its module docs).
- A corrupt file is `StorageError::Other`, so no caller can tell it from an IO
  failure; a `Malformed` variant waits for one that branches.
- `JOINTS_1`/`WEIGHTS_1` are not read and not warned about; morph targets are
  dropped while their weight curves are read.
- One square page holds every base-colour image, so many large textures cost
  `layers x extent^2 x 4` bytes.
- No rigged asset (`CesiumMan`, `RiggedFigure`, `Fox`) has been imported in a
  test: the importer's own fixtures are built by hand, and the models
  `apps/viewer`'s shelf manifest imports in CI wear no skin.
- **`occlusionTexture.strength`** is read nowhere and no `Skip` says so; the
  shader applies the map at full strength, the glTF default. It needs a field in
  the full `GpuMaterial` row. None of the shelf models sets it (not checked
  since 2026-09-06).
