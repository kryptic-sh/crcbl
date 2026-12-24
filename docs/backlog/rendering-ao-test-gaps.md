# Ambient occlusion: unswept bounds and unheld views

2026-09-03

- Only `the_tangential_occlusion_line_does_not_step` reads what ships: every
  other test in `forward_e2e/occlusion.rs` runs at `Knobs::SPARSE`, so
  `MAX_HALO`, `MIN_SWING`, `MIN_TECHNIQUE_GAP` and the terracing, intensity and
  radius bounds describe a picture no player gets. Re-sweep at the shipped
  counts.
- The step measure counts two levels or more, so a line that shifted by a
  constant, or wandered at one level, passes.
- `Scene::Ao` has no open flat surface turned away from the frame's centre, so
  it cannot see the tilt-sign vignette; only the probe test would.
- **The low tier's scalar pass is not chosen.** `r_ssao_technique` (`gtao` or
  `hemisphere`) has no settings key. The input is the two techniques' cost where
  the low tier runs, lavapipe and a browser (lantern, the `ssao*` rows). Only an
  RX 7900 XTX has priced both: `ssao` 0.209 ms shipped against 0.054 ms with
  `hemisphere`, shard at 1080p, 2026-09-30 ([rendering notes](../rendering.md)).
- **Alcove's seam, far side:** only the gather is split, so both blurs and the
  upsample take the console's depth tolerance on both sides
  (`SEAM_BLOCK_RESIDUE` bounds it). Splitting the filters costs two more
  scissored marches; accepting it is what happens today.
- No bent-direction pose witnesses the reflections plan's escalation clause (it
  needs an occluder within one radius behind a silhouette), and
  `run-alcove-views.sh` holds neither `--camera` nor the `--force-*` flags (read
  the `[HUD]` line).
- **The comparison seam undercounts draws:** `FrameCounters`' `draws`,
  `instances` and `drawn` leave out `Ssao::add_passes`'s second march (13
  against 14 on the mesh demo, 2026-11-01). Count the seam term in
  `recorded_fullscreen`, or say on `FrameCounters` that the counters describe
  the frame without it. Tests comparing counters hold `ssao_split_switch`.
- **The AO constants were never judged on the term alone.** Difference lantern's
  golden view with and without `--no-ao`, then re-read the corner and silhouette
  profiles; `DEPTH_TOLERANCE_RADII` is derived, not tuned.
- The blur weighs depth only, so two surfaces that meet (`Scene::Ao`'s crease)
  brighten by a level or two in that row; a normal term would fix it.
- The halo check reads `Scene::Cube` at fixed pixel coordinates
  (`PYRAMID_UNDERSIDE_RIM_AT`), so a camera or mesh change reads as a halo.
- Nothing holds that each of the two marches reads its own uniform block: the
  seam test in `forward/tests/effect_passes.rs` still passes with both pointed
  at one buffer.
