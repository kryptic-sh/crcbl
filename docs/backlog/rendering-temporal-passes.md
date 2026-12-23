# TAA, temporal SSR and the motion target's consumers are unbuilt

2026-09-24

All wait on [the history decision](rendering-temporal-goldens.md). The motion
target is written (`MOTION_FORMAT`, `Rg16Float`; texture-coordinate space,
current minus previous, `+y` down, so a history is read at `uv - motion`) and
nothing samples it.

Owed by the first consumer:

- The sky and every uncovered pixel read zero motion; reproject the far plane
  through `previous_view_proj`.
- The attachment has no `SAMPLED` or `TRANSFER_SRC` usage.

No frame has measured the mesh-shader stage's vector: `mesh_e2e/motion.rs` opens
without `MESH_SHADER`, and only a text guard holds `mesh_cluster.slang` to the
vertex path.

The rungs:

- **TAA:** a subpixel jitter on the projection (the screen-space shaders'
  unprojection already keeps the off-centre terms; a test in `camera.rs` guards
  them) and a history with neighbourhood clamping. Not decided: the jitter
  sequence, whether TAA is a rung of `Antialiasing` (the one-row decision has no
  temporal option), and whether it resolves before or after the tonemap. Tests:
  a still camera converging on a supersampled reference, bounded ghosting in
  motion, and a disocclusion.
- **Temporal SSR:** a history target, reprojection, clamping and a disocclusion
  reject.
- **Temporal upscaling:** part of [the upscale pass](rendering-upscale-pass.md).
- **Per-object motion blur:** needs no history, so it is not blocked; no design.
