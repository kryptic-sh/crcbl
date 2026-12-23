# EW's engaged raid tick p95 rose about 6% in 0.16

2026-11-03

EW measured (Windows, 9950X3D, interleaved quiet rounds) tick p95 up about 6%
from 0.15 to 0.16, kept by 0.17, while medians fell. The 0.17 joint limits are
cleared. Suspects, unconfirmed: 6632d416 (the midpoint split for a jointed body
on contacts adds work and changes when ragdolls sleep), and 007a68f8 and
9724cb89 (Windows rig bits changed, so the deaths are other trajectories).

Next, on EW's side: count awake ragdoll bodies at the p95 ticks, to tell more
work per body from more bodies awake. Nobody has profiled 6632d416.
