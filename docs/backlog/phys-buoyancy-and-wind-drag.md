# Buoyancy and wind force providers

2026-08-27

Rung 7, "Pool and gale". There is no `WaterQuery`, `crcbl-phys` reads no
`WindQuery`, and bodies have no medium properties. The design is
[plan 55](../plan/55-water.md) decision 13 and [plan 56](../plan/56-wind.md) W4:
crates and balls in a pool under gusts, with counters for submerged fraction,
depth against Archimedes, and drag.
