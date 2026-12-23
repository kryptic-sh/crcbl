# Water rung 1: artefacts and what no frame has drawn

2026-09-15

Rung 1 of [the water plan](../plan/55-water.md) and tide's milestone 1 are
built.

- **Refraction artefacts:** a rejected sample shows the straight-through floor
  (a ghost of the occluder, visible above the post in `still_pool.png`);
  refraction is one step, an estimate under a sloping floor; tide's courtyard
  goldens show a second image of the deep end's lane line and wedge ghosts at
  the end walls, not diagnosed. Options: fade the offset near a rejection, or
  march the depth copy.
- **Not drawn by any GPU frame:** the surface's froxel-fog branch, analytic fog
  with a non-zero density, probe-lit and atmosphere-lit reflections, water in a
  secondary view.
- **Unpriced:** a deliberate browser price (fixed canvas, warm-up, sample count;
  `sample/21-tide.md` has one boot's figure), and a cheaper sun shadow filter
  for the scattered term than the full one per water pixel.
- The surface grid is fixed at one metre and bodies are not culled.
- `still_pool` has thin margins on SwiftShader (0.67% of pixels over tolerance
  against 1%); a red there is the first place to look.
- Tide's windowed run, macOS and Windows are unverified, and no golden holds a
  stub room.
