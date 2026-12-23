# MSAA rungs are unbuilt; what CMAA2 left

2026-09-24

**MSAA 2×, 4× and 8×** are the rungs above CMAA2 on the one `Antialiasing`
ladder (decisions in [the rendering notes](../notes/rendering.md)). Everything
in `crcbl-render` is single-sample. It needs:

- A multisampled depth prepass; the forward pass's colour, reflectivity and
  motion targets then go multisampled and need resolving.
- One depth resolve feeding `ssao.slang`, `ssr.slang` and Hi-Z. Which sample it
  keeps is not decided: the occlusion cull may want the other one from SSR.
- Alpha-to-coverage for card grass and hair ([grass](../plan/57-grass.md),
  [hair](../plan/58-hair.md)).
- Opt-in only, so no golden moves. An observer on `Scene::Aa` (a softened band
  and a supersampled reference), CMAA2's cost protocol, and every backend.

Nobody has measured the resolve, which is the gate on calling FXAA and CMAA2 the
right answer here.

**CMAA2:**

- `EDGE_THRESHOLD`, `LOCAL_CONTRAST_ADAPTATION_FACTOR` (`cmaa2_edges.slang`),
  `U_SHAPE_WEIGHT` and `MAX_LINE_LENGTH` (`cmaa2_shapes.slang`) are this
  transcription's choice; nobody has diffed them against Intel's source.
- The accumulation buffer is 16 bytes a pixel (about 33 MB at 1080p), transient
  and unmeasured; a two-word form is the first thing to try.
