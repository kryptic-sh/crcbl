# Shadow atlas: tile size, demotion and filter gaps

2026-08-31

- **Decided 2026-09-25, not built: the atlas size is a tier knob** (the browser
  keeps 768-texel cells, desktop tiers grow). The tile is what limits quality:
  at the physical sun's radius PCSS barely differs from a fixed filter, so
  `SHADOW_SUN_TAN_RADIUS` is an artistic value. Each tier's size waits on the
  far-boundary wobble and dune acne counts at 768 and 1024, PCSS re-swept and
  the wasm peak; a change re-blesses every shadow golden and rescales the bias
  constants.
- `MIN_TILE`, `TILE_LEVELS` and `WHOLE_CELL_COVERAGE` are not fitted: the anchor
  is the conservative end of what existing goldens allow (about three texels a
  pixel at 1080p). One texel a pixel is a re-bless with a quality sweep.
- Demotion: the browser tier is unpriced, nothing compares a demoted penumbra
  with a whole cell's, and no test churns several lights through the allocator.
- **Lantern's brass block has a scalloped fringe** along its foot, from the
  normal offset at a silhouette. The targeted fix scales the offset down where
  the receiver's depth derivative says silhouette.
- `volumetric.slang` ignores the filter selector and the per-fragment width. The
  drift guard in `volumetric.rs` compares its `tile_pcf` with `mesh.slang`'s as
  text, so rework that first.
- `tile_pcf`'s early-out trusts five filtered comparisons to agree exactly, so
  two rasterisers could disagree by a whole penumbra, and the five taps of
  `SHADOW_PROBE_INDEX` were never swept.
- **The point faces are unpadded:** `tile_pcf` clamps taps half a texel inside
  the tile, so an edge is under-filtered along the twelve cube edges. A border
  of padding per tile is the named fix, if a seam ever shows.
- `SHADOW_LOD_BIAS` is one constant for every cascade, and no test compares the
  atlas itself for a DAG mesh (only the cut it selects and the colour frame).
- The cascade fit is a sphere centred on the eye, about half as dense as a
  frustum-fitted box; taken on purpose, since a tight fit branches on the
  projection.
- Sun bias: cascade 0 is measured on sundial's pavement pose. No measurement of
  the 0.185 m over-reach at lantern's sill edge since the normal offset was
  found, and dunes acne has no number.
