# Grass: what the built rungs left

2026-09-17

G1 to G3 of [the grass plan](../plan/57-grass.md) are built; G4 to G6 and T1 to
T3 are its slices. Left in the built three:

- **Not in the depth prepass** (decision 1 wants it). Price it where cards
  overlap several deep, not on `Scene::Meadow`.
- **No frustum or occlusion cull** in generation, only distance: the plane test
  cannot be held bit-identical to the CPU mirror, and the Hi-Z pyramid is built
  after the grass pass.
- **Lambert only:** no specular lobe, probe irradiance, ambient occlusion,
  contact shadow or fog, a rectangle light is skipped, and blades seen from
  behind are nearly black (no translucency).
- The card is authored in arithmetic and a field cannot name a texture (needs an
  asset seam, a layer per blade row and a cook with `--check`).
- The blade row is the nearest cover texel, where decision 2 asks for a gather
  and a weighted pick. `CELLS_PER_TILE` is an engine constant, so density is
  only the tile size.
- No per-blade sine bob (decision 5): the pass has no time input. A shell layer
  bends by `share²` of the lean, on purpose, unlike decision 5's wording.
- At 16 shells over 0.55 m the layers show near the camera (a per-distance shell
  count or near fins). `BLADE_FAR_WIDEN` and `CLUMP_DOME` are chosen, not
  measured.
- **Unpriced in a browser** (no meadow demo with a debug panel).
