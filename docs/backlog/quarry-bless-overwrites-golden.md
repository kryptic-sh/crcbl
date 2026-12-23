# Blessing Quarry's goldens writes one over another

2026-12-23

`the_three_paths_committed_goldens_agree_at_both_dolly_stops` in
`apps/quarry/tests/device/goldens.rs` compares committed PNGs through
`Golden::check`, which writes the reference under `CRCBL_BLESS=1`, so the
indirect-count image lands in `mesh-shader-dolly-start.png` unless the
mesh-shader test writes after it. Found by reading. Use `crcbl_golden::compare`,
which writes nothing.
