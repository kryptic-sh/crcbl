# Geometry-path LSB budgets are only measurable on CI

2026-08-27

`path_lsb_channels` (`crates/crcbl/tests/render_e2e.rs`) allows one-LSB
differences between geometry paths: `(16, 1)` for Dunes, PointShadow, Ssr, Ao,
AlphaMask, DoubleSided and StillPool, `(16, 2)` for Probes. CI's lavapipe job
(Mesa 26.2.4, LLVM 22.1.2) prints "differ, worst by" lines; in run 51227357851
only `double_sided` read nonzero (1 channel). Nothing fails on drift, and the
doc comment's figures are from Mesa 25.2.8. Tighten the budgets to what CI
reads, or annotate the counts.
