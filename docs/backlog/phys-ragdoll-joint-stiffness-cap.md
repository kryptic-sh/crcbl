# Ragdolls above 24 substeps blow up: cap joint stiffness?

2026-11-01

EW's report, measured on a comparable 56-body mannequin
(`crcbl-ragdoll/tests/creep.rs`). Its main cause, a solver defect, is fixed.
What is left: above 24 group substeps that rig blows up, as it did before the
fix (38.5–63.3 krad/s at 32 after it, measured before the no-contact skip). A
group's joint stiffness scales with its substeps (240 Hz at 16, the generator's
default and what EW uses; 360 Hz at 24; 480 Hz at 32). Runs asleep of five
within 40 s: 4 at 4 substeps, 3 at 8, 4 at 16 and 24, 0 at 32. All of these
predate the soft limits and the anatomical profile (`5024d3fd`, `8f251aee`,
`071f9470`) and have not been measured since.

Options:

- Cap a group's joint stiffness at 240 Hz whatever its substeps. At 32 substeps
  4 of 5 then slept (on the fix before its no-contact skip).
- Or document 24 substeps as the most a ragdoll should ask for, and lower the
  editor's substeps row, which offers up to 32, to match.
- Not: dropping the scaling, which reds
  `more_substeps_for_the_bridge_hold_it_closer` (2.184 m sag against 2.100).

Recommendation: the cap (not an answer). The default and the bridge test (12
substeps, 180 Hz) stay under it, so neither changes, and it also covers a rig
file or a `set_substeps` call that asks for more, which a documented limit does
not.
