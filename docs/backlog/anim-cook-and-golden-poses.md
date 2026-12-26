# Animation: no cooked clip format and no golden-pose test

2026-08-27

**No cook.** The design: `crcbl import --skeletons --clips` writes per-clip
curves resampled at a fixed rate and quantised (curve fitting only if size
demands it) and a skeleton as a flat joint array keeping names, versioned like
every bake. Blocked on it: conservative animated bounds (see
[the skinning prepass](skinning-prepass-gaps.md)), per-clip hitbox tracks for
the [prediction and lag compensation](../plan/prediction.md) plan's lag
compensation, and the server strip (root track, events, duration).

**No golden pose test**, and none is blocked: hash each clip's joint palette at
fixed times for Fox, CesiumMan and RiggedFigure, shown red by perturbing a
keyframe. It owes vendoring those models. The clip conversion lives only in
`apps/viewer/src/anim.rs` (the skeleton half is `crcbl::scene_rig`), so the test
is viewer's until the conversion moves into a crate (milestone 5 of the
[puppet](../plan/sample/puppet.md) sample plan).
