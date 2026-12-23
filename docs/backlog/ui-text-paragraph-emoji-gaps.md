# Paragraphs, colour emoji and scrollbars: what is not built

2026-10-16

lyr and pikr are the callers; each gap needs only one to ask.

- **Paragraphs:** no `text-overflow: ellipsis`; a run paints no `background`
  (pikr's highlight may want it); no keyboard focus on a link run; no `bolder`,
  `lighter`, `oblique`, fractional weights or `font-synthesis`; no registering a
  face under another weight; no inline images, underline styling or
  `line-through`; no strut, and each run draws its own underline position.
- Untested: a paragraph in a clipped or scrolled block, centred lines, a bitmap
  run beside a parsed one, a real bold or italic TTF beside a regular one.
- **Cut lines** (`text-overflow: ellipsis` on a span, `Ui::text`): `white-space`
  is only `normal` and `nowrap` (which still breaks on a newline); no string or
  two-value `text-overflow`; a ligature across two clusters can be cut; the fit
  is against the unrounded width, so a box at a fraction of a pixel can be up to
  half a pixel narrower than its cut line. Untested: the "…" glyph in a
  registered font and a cut span's pixels.
- **Emoji:** no uncompressed BGRA CBDT or `jpg `/`tiff` sbix graphics; the
  foreground palette entry draws black; palette 0 only; COLR variations at the
  default location; no per-frame budget; fallback faces are not synthesised; a
  taller fallback glyph does not grow the line; `ellipsis` picks "…" by the
  primary face. A real Noto or Segoe emoji is not tested (Noto flags against
  `MAX_COLR_LAYERS` unknown), nor the quads on a GPU, nor several COLR paints.
- **Scrollbars:** none horizontal, no click-on-track paging, and none appears by
  itself on an `overflow: scroll` block.
