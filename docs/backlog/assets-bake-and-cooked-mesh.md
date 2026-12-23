# `crcbl bake`, `PackSource` and the cooked mesh are unbuilt

2026-09-25

The rules are in [the tooling notes](../notes/tooling.md) (the 06-assets-scenes
record). Every mesh is imported from glTF or built from RON at load.

- **`crcbl bake`** packs a `.scn/` and its cooked assets into one blob for
  shipping and the browser; `PackSource` serves it as an `AssetSource` (a
  blanket `StorageSource` impl was declined to leave it room). `crcbl icon bake`
  was meant to be part of it.
- **The cooked mesh** starts at version 0, refused when unknown, in
  `MeshVertex`'s split-stream layout with the cluster and LOD tables beside it.
  No migration before 1.0: re-import.
- **`crcbl import <gltf> --out <dir>`** is refused by name. `Scene::save` can
  write a `.scn/` now, so what is owed is deciding what an import writes (a
  scene naming the glTF, or cooked meshes beside it) and the verb.
