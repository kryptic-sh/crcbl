# Sundial: shadow claims no arm reads

2026-09-05

`apps/sundial/tests/golden.rs`; CI runs it on lavapipe. No bound was loosened to
get there.

- The cascade cross-fade is not read on `box`: its walk is flat, so the ratio is
  noise. It needs a second quantity (the step against the window's spread).
- Every fixture-pose reading crosses the split on one column, so moving the
  colonnade or a sun can leave an arm with none (it then refuses the run).
- Only `pcss` is read from a second camera besides the shipped rung; `disc` and
  `box` stay on the fixed pose, and acne is counted on one patch of pavement, so
  a filter wrong only in the outer cascade passes all but a golden.
- The bias pair cannot be read at `NOON_TICK`: the plinth's shadow is too short.
  It wants a second, thin caster.
- The seam comparison draws without the AA resolve, which carried the seam past
  its band, so the selector is not asserted on the shipped effect stack.
