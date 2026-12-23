# Pass fusion is unbuilt; auto-exposure's gaps

2026-09-24

**Fusion (decided 2026-08-30), two round trips to remove:**

- The tonemap writes the resolve's gamma-corrected luma into alpha for
  `fxaa.slang` and `cmaa2_edges.slang`. The lane becomes three-way: coverage on
  a transparent view (which takes no AA), luma when a resolve follows, `1.0`
  otherwise; the resolve still writes `1.0`. Moves any golden whose target alpha
  is read.
- The exposure histogram bins the bloom chain's first downsample (or builds its
  own quarter level without bloom). That meters the frame without its glow,
  which the exposure e2e decides.

Both are priced on the per-machine baseline; the AA observers' counts and
`mesh_e2e/exposure.rs`'s percentile must not move.

**Auto-exposure:**

- No sample or settings key sets a rate
  (`ForwardRenderer::set_exposure_adaptation`); a rate is not a bool, so
  `VIDEO_KEYS` needs a second kind of key.
- The adaptation is linear, by the no-transcendental rule. If the end of the
  roll reads badly, the answer is a baked `1 - exp(-x)` table.
- Nothing has compared a WebGPU frame's histogram with the host's.
