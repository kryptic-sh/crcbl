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
- **Emoji:** no uncompressed BGRA CBDT or `jpg `/`tiff` sbix graphics; the
  foreground palette entry draws black; palette 0 only; COLR variations at the
  default location; no per-frame budget; fallback faces are not synthesised; a
  taller fallback glyph does not grow the line; `ellipsis` picks "…" by the
  primary face. A real Noto or Segoe emoji is not tested (Noto flags against
  `MAX_COLR_LAYERS` unknown), nor the quads on a GPU, nor several COLR paints.
- **Scrollbars:** none horizontal, no click-on-track paging, and none appears by
  itself on an `overflow: scroll` block.
