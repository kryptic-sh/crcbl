# A failed `ForwardRenderer::build` leaks the probe gather

2026-12-23

A later step's failure leaks the probe gather, for a description with
`ProbeUpdate::EveryFrame`, the only one that builds a gather. Found by reading,
not reproduced. The fix and its test are slice R25 of
[plan 64](../plan/64-file-splits-render.md), before `build` is cut.
