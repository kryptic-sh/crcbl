# Windows lavapipe compares no crcbl golden

2026-08-20

`vk-e2e-windows` renders on a different Mesa build from the one the references
were blessed on, so `render_e2e`, `sprite_e2e` and `mesh_e2e` stay out of it.
The only goldens it holds are `crcbl-vk`'s own `vk_e2e` ones, which pass.
`Tolerance::RASTERISER` (`crcbl-golden`) was measured between radv and one
lavapipe, never between two, so whether the other goldens hold there is unknown
(not checked since 2026-10-23).

To close it, run the three suites in that job once and read the diffs. If they
hold, keep them as steps. If not, the standing rule is to flatten the fixture or
drop the golden, never to widen the tolerance or bless per driver
([the rendering notes](../notes/rendering.md)).
