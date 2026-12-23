# GPU passes: unpriced candidates

2026-09-17

[Parked](perf-review-parked.md).

- **PCSS blocker search** (adaptive mode only): price it in cascade fade bands,
  lit and shadowed interiors and contact edges.
- **Probe updater** regathers every probe every frame.
- **Light clustering** redoes per-tile work per froxel on every frame but a
  sun-only one; a frame with no lights or mixed lights pays it, and a skip must
  still reset froxel counts and report overflow truthfully.
- **An AO-shaped depth pyramid for SSAO** (`hiz`'s `max` chain is the wrong
  reduction): at most the 0.07 ms halving the radius removed, less its own build
  pass, and it moves the AO goldens ([rendering notes](../notes/rendering.md)).
- `bloom-composite` is a full-resolution copy.
- **Volumetric fog dispatches at zero density.** A skip must not expose stale
  volume data and water reads the same effect bit.
- **SSR's march** was about 0.25 ms of shard's 0.46 ms `ssr` at 1080p at full
  scale (`r_ssr_resolution` now lowers it per tier). One mipped Hi-Z image (a
  compute reduction) is unmeasured.
- Vertex stages index `visible_instances` twice since the shared run region;
  measure a vertex-heavy scene.
