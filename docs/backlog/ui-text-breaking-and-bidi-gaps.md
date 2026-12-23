# Text shaping, line breaking and bidi: what is not done

2026-10-17

pikr asked for this work. Shaping (`harfrust`), UAX #14, #29 and #9 ship in
`crcbl-ui`. Left:

- **Script and language** come only from `guess_segment_properties`, so `locl`
  never applies; no cache of shaped words (spans keep their layouts, faces their
  shape plans); a word split across fonts is shaped in pieces; a font kerning
  against a space draws unkerned.
- **Unicode versions differ** across the three crates (15.0, 16.0, 18.0). No
  dictionary breaking (Thai, Lao, Khmer, Myanmar break only at spaces), no
  hyphenation or soft hyphen, no locale tailoring.
- The bitmap font's span path and ellipsis split only at `\n`, not U+2028 or a
  lone CR, and the bitmap font is not reordered for bidi.
- A long space-less paragraph re-shapes its rest at every line when the cut is
  unsafe (quadratic); re-shaping around the cut would bound it. Not measured.
  Right-to-left paragraphs copy their levels once per line.
- **Arrows move in logical order**, a caret at a direction boundary has one
  place, and a right-to-left input's trailing spaces can sit left of its box,
  where scrolling does not follow. No `direction` property or `dir`.
- `TextLayout::caret` has no golden.
- **No real complex-script or right-to-left font is tested**; a cut cluster
  check (`Filler::cut_at`) is not mutation-tested.
