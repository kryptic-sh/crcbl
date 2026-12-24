# Normal maps: no tangent generator and no roughness mips

2026-09-06

Both decided 2026-09-06 and not built
([the rendering notes](../notes/rendering.md)).

- **Tangents:** MikkTSpace through `bevy_mikktspace`, for a mesh whose file
  carries none. The crate is not yet a dependency.
- **Toksvig roughness mips**, so a minified normal map does not sharpen the
  highlight.

Not covered by a test: the normal chain is observed at its bottom level only,
and the importer's normal resample has no end-to-end test
(`crates/crcbl/tests/gltf_e2e.rs` imports no `normalTexture`).
