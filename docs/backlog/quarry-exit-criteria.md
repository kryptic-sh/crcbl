# Quarry: verdicts, a browser budget and views nothing has checked

2026-08-27

The sample's rules and measured figures are in
[the samples notes](../notes/samples.md) (_quarry (14)_). Milestones 1 to 3 and
the tiling half of milestone 4 are built; the skinned prop waits on
[attribute collapse](rendering-lod-skinned-collapse.md).

- **Three-way comparison, not judged:** the mesh path and the indirect paths
  differ at the dolly's far stop (the figures are in the notes). A human has to
  say whether that reads as the same scene at the same budget, and the verdict
  is recorded beside the figures with the goldens it was made against.
- **Seam review, not done:** `quarry_face(CELLS)` and `quarry_tile` looked at by
  eye and recorded. It cannot pass while UV and normal seams drift.
- **Browser frame budget, not recorded** for `/demos/quarry/` on
  `IndirectPerBatch`. It wants a machine with a browser GPU.
- **Quarry's face has no cone rejection:** `ClusterCull::cone_rejects` is zero
  on it, so the sample shows nothing of that cull (the count itself is held by
  `the_chunked_task_stage_counts_every_pair_once`). The engine's debug panel row
  in `crcbl_render::counters` shows survivors only.
- **Heatmap seen by eye on one card** (RX 7900 XTX). The LOD tint and the
  heatmap were never looked at in a browser, where WebGPU takes no mesh path.
- `ForwardRenderer::set_lod_error_budget` takes any `f32`; `--lod-budget`
  validates and the setter does not. Tightening it is an API call, and an
  orthographic camera writes negative infinity through the same field.
- **Browser gate:** the `waiting` row's `geometry` half cannot be shown red (a
  page has no `--force-geometry`), and quarry has no `backdrop` row.
- The window draws with `DirectionalLight::default()` and the goldens pin their
  own sun, so a screenshot and a golden are lit differently.
- The headless harness (`tests/device/harness.rs`) opens under
  `SettingsSource::None` and builds its own renderer, so only a unit test in
  `gpu.rs` covers that the player's settings reach the sample.
