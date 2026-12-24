# Skinning prepass: dispatch, bounds and refused frames

2026-08-27

- **One dispatch per animated range**; a GPU-driven form needs a range table the
  shader can index, a second layout to pin against `slangc`.
- **No cooked animated bounds.** A skinned instance is culled by the caller's
  box (`SkinnedInstanceDesc::bounds`, `set_skinned_bounds`). EW passes one;
  `apps/puppet`, `viewer` and `editor` do not, so they draw and dispatch every
  skinned instance everywhere. Puppet's `Character::place_at` rebuilds the
  record from its description, so the box belongs there. The saving is
  unmeasured: EW saw about 0.17 ms of skinning for 16 off-screen enemies
  (Raphael iGPU, low tier, 2026-11-01); price it with `set_skinning_culls` both
  ways.
- **A refused frame still counts its dispatch.** `point_skinned_instances` moves
  the previous base without asking whether the frame was submitted, so the next
  frame can subtract against a half nothing filled. Not observed;
  `shadow_pass_ran`'s atomic is the fix's shape.
- Bad joint indices are refused at `begin_frame` and clamped in the shader, but
  not diagnosed at import: a glTF primitive does not know its skin.
- **A `Geometry::Dag` cannot be skinned:** `reserve_skinned` panics on one, so a
  skinned mesh has no LOD.
- **The mesh stage's base override is proven red on Vulkan only.** A skinned
  draw through DX12's mesh stage, and the sabotage on WARP or Metal, were not
  run: on an RX 7900 XTX the test cube draws through the vertex stage.
- `GpuInstance` carries `INSTANCE_STRIDE` bytes per instance per frame slot; its
  cost is unmeasured.
