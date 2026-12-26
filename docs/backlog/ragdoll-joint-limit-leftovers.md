# Ragdoll joint limits: what the three layers left

2026-11-01

The [ragdolls](../plan/ragdolls.md) plan's three layers are built. Its "Where it
stands today" paragraph still describes the circular cone from before them.

- **A zero swing half-angle is refused.** Build the two-sided lock row (Jolt's
  form) if a ball with one axis locked is needed; a hinge or a small angle
  serves until then.
- **Not measured:** the cost of the per-solve Eberly bisection, and soft-zone
  hertz above the rigid rows' 60 Hz.
- **The editor has no rows for soft zones, `swing_x_axis` or `fold`**
  (`apps/editor/src/panel/rig.rs` keeps them as the file has them); needs an
  on/off row per zone, since Reflect reads no `Option` or list. `to_desc` writes
  no fold list (harmless today). The editor's rest-pose warning has no UI test.
- **The editor still generates with the anatomical profile off**
  (`apps/editor/src/app/meshes.rs` passes `GenerateSettings::DEFAULT`).
- **Soft swing from a description** is tested only for equality with layer 1's
  builder.
- **Unsourced ranges** in `Humanoid`: hip rotation, a thumb's base, the ankle's
  toe-in/out, the toes. NASA's front-view arcs are unconfirmed and unused.
- **Unmatched names:** Rigify `DEF-*` and Daz (`lThighBend`, …) keep the default
  ball; a `pelvis` the matcher misses also turns off the off-tree fold; twist
  bones are spliced only above a matched limb bone.
- **Assumptions not checked on real assets:** elbows bend forwards from the
  bind, the thumb bends towards palm minus radial, `_l` is the left, wrists,
  ankles, spine and neck are at anatomical zero. Run on EW's real skeleton and a
  Mixamo export; Rigify, Daz, MetaHuman and UE4 mannequins and the shoulder's
  twist sign are unverified.
- The head size assumes an upright bind (`HEAD_FROM_HEIGHT`); a crouched bind
  gets a small head.
- The default rig's finger cones broke by up to 2.6 rad for a tick in
  head-strike runs, before and after the profile.
