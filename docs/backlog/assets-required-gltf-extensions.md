# glTF: the CLI and the editor accept a missing required extension

2026-12-24

An asset lists in `extensionsRequired` the extensions it needs to load or
render. `import_gltf` imports one whose required extension it does not
implement, warns, and names it in `GltfScene::unsupported_required_extensions`.
`crcbl lod` and `crcbl import` (`gltf_open::open`), the engine's mesh measuring
(`crcbl::scene_mesh`) and the editor (`Shelf::build`) then go on to convert,
measure or draw something the file does not describe.

Decided 2026-12-24, not built:

- `GltfScene::require_supported` returns a `StorageError::Other` that names
  every missing required extension.
- The CLI, mesh measuring and the editor call it. `apps/viewer` keeps loading
  and warning, because it exists to open the file somebody is holding, and
  `import_gltf` keeps importing, so a game decides for itself.
- The importer's warning stops saying the asset is drawn, which not every caller
  does.
- A test per refusing caller, and a changelog entry.

Many models of the Khronos corpus require an extension the importer lacks (the
count is in [the tooling notes](../notes/tooling.md)), so those would be
refused.
