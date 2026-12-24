# Editor: asset browser and mesh gaps

2026-10-01

- **An asset's textures are not drawn** (materials by factors, `NO_PAGE`): it
  needs pages added after `with_scene`, bindless, or resampling onto shared
  pages.
- A renderer rebuild per new asset and nothing unloaded, unmeasured.
- An OS drop is ignored; no import from the browser, by drop or by pasting files
  into it (the design asked for both).
- The pane lists on open and Refresh only, and a changed asset is not
  re-measured (`MeshLibrary` remembers every result). No thumbnails.
- `Mesh` has no scale; the asset key is free text with no picker.
- Untested: a glTF of several nodes and primitives, a `Pending` source, a turned
  mesh's drawn parts. A workspace nested in another `Cargo.toml` takes the
  nearest root.
