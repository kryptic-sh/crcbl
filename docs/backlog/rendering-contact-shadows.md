# Contact shadows are built and parked outside the default stack

2026-08-31

- **The flip into `DEFAULT_STACK`** re-blesses every golden and adds the
  README's pass-list entry. Until then no golden draws the term: negating the
  march's sun direction leaves the whole `crcbl-render` suite green. No device
  test draws the pass on any backend either: only null-backend tests build it
  (`partial_builds.rs`, `lazy_passes.rs`).
- The browser tier is unpriced; an `autoexec.cfg` line can set `contact_shadows`
  in a demo the gate drives.
- Spot and point lights get no contact term (a second march each).
- No debug view shows the mask, which is how a wrong march would be read.
- When tuning: at 1080p the 15-pixel `MAX_REACH` binds, not `RAY_LENGTH` (0.25
  and 0.50 m draw identical frames).
