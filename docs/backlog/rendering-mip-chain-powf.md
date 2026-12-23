# Mip chains are built with each host's `powf`

2026-08-29

`crcbl-frame`'s mip chain converts sRGB with `f32::powf`, which is each host's
libm, so a level below 0 can differ by a byte between the runners that bless and
check goldens. No golden has moved on it. A decode table and an exact encode
would make the chain the same everywhere, if a re-bless ever disagrees by one.
