# UI text frame cost: what kept layouts left

2026-10-31

EW measured a 180-label stash view; shape plans are now cached per face and an
ellipsis draws the layout its cut measured (2.04 → about 1.4 ms). Left:

- A kept layout is copied once a frame where aligning moves it. Aligning at
  layout time would remove the copy; drawing at a shifted origin is not
  bit-identical.
- **The ellipsis estimate's error sources have no committed test** (`Estimate`
  in `tree/ellipsis.rs`): removing the unsafe-point guard still passes with the
  committed font and fails with system Roboto. A fixture font with a kern
  against "…" above 0.25 em and a `calt` before "…" would pin it. A wrongly
  rejected probe (a shorter cut) goes unnoticed.
- One layout with more live texts than `TEXTS_KEPT` drops and re-measures some
  each cycle.
- SipHash through the tree is 3–4% of the frame
  ([dependency calls](dependency-calls.md)).
- `DrawList::text_glyphs` still allocates a glyph `Vec` and an `Arc<str>` per
  command each frame.
- Labels drawn as separate cycles on one `Ui` share node keys, so hover, press
  and focus are one slot and only the last is hit-tested. Worth documenting.
- `Shaper::plan` has no multi-threaded test.
