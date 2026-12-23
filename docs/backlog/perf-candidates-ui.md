# UI emission and panels: unpriced candidates

2026-09-17

[Parked](perf-review-parked.md). What kept layouts left has
[its own item](ui-text-shaping-cost.md); retained geometry was declined
([notes](../notes/rendering.md)).

- `Ui::layout` collects root indices, and `place` a temporary per-node vector,
  on every layout.
- Emission builds labels under an empty inherited clip (about 0.35 ms for 1024
  sans labels); how often a real scrolled panel does that is unknown. A guard
  must use the draw list's clip, not the parent's rectangle.
- The editor's `Panels::frame` collects a scroller-key vector before `scroll`
  returns on a zero delta.
- The inspector's `vector_row` owns an axis segment per row, and `leaf_row`
  clones `Value::Text` each build.
- Sundial and alcove rebuild and clone their GPU timing rows every draw, hidden
  panel or not (the exit summary needs the last one).
- `SettingsStack::get` splits a dotted key into a vector per layer, and a
  visible options panel rebuilds `dump` each frame (about 34 us).
- Console completion case-folds every candidate into a new string.
