# Ragdolls that stay awake, and the handoff's architecture bits

2026-11-01

Asked by EW, whose backlog waits on this. EW measured on 0.16.0 (2026-11-01):
corpses on its range's floor sleep in 143–216 ticks, the two struck along ±z
included, and the one thrown off a ledge in 239, inside the 360-tick timeout.

- **The raid demo's engaged corpse still settles only by that timeout.** EW has
  not looked into why. EW had not adopted the anatomical profile (0.17.0), so
  whether it sleeps with that is the first thing to see.
- On crcbl's comparable rig, before 0.17.0: `spine_02` to `spine_04` and
  `neck_01` (0.29–0.78 kg, between a 3.1 kg pelvis and the upper body) chatter
  at 7–22 rad/s under ±z strikes (over eight perturbed runs +z slept in 4, -z in
  2), and at eight substeps the light fingers keep two of five runs awake.
  `max_mass_ratio` bounds only a jointed pair; a generator rule on subtree mass
  is the candidate. Not measured since.
- **A handoff spawn's bits differ by architecture:** `RagdollBinding::new` and
  `motion_from_previous_pose` (`crates/crcbl-anim/src/ragdoll.rs`,
  `ragdoll/motion.rs`) go through glam's `f32` `Palette` and `Mat4`, whose SIMD
  backends group differently. Animated handoffs only. Fix: compute globals and
  body offsets in `f64` (or unfused scalar `f32`) there. The test holds 1e-6
  relative until then.
- `crcbl-anim`'s `f32` glam calls (`slerp`, `from_rotation_arc`) are unlinted;
  presentation only, caught by review.

Declined: swapping `crcbl-phys`'s Box3D `b3Atan2` for the engine's, which would
move every joint angle's bits and the pins on them.
