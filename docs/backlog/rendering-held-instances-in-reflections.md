# A held weapon reads as glass under reflections: how a game keeps it out

2026-10-29

Asked by EW, who wants to be told when it lands. The screen-space march paints
the floor behind a first-person gun onto it (roughness below
`ssr::ROUGHNESS_CUTOFF`). Options:

- **A per-instance flag:** exact, one more bit in the instance record and the
  reflectivity attachment, set by the game.
- **A near-distance fade in `ssr.slang`:** no API, but a heuristic that also
  fades a mirror held close.
- **A view-model pass after reflections:** the largest change, a second depth
  range and a pass. It changes the
  [first-person rendering](../plan/first-person-rendering.md) plan, whose
  viewmodel pass takes the HDR and post stack with the scene.

Recommendation (not an answer): the per-instance flag, because it is exact and
much smaller than the view-model pass, which can still come with the
[first-person rendering](../plan/first-person-rendering.md) plan.

The environment term above the cutoff is
[sky occlusion](rendering-sky-occlusion.md).
