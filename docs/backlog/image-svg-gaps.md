# SVG rendering: what is refused or unverified

2026-10-16

pikr asked that an unsupported feature be a decode error, never a partial icon;
`svg`'s module docs list what is refused. Judged against resvg by CI's
`svg corpus` job.

- **Filters:** primitives beyond the drop-shadow set (`feBlend` is in one
  Papirus icon), filter functions, `BackgroundImage`/`FillPaint` inputs, `href`
  between filters, `edgeMode`; drawing outside the square that a filter could
  move in; sizes other than 48.
- **`<image>`:** no media-type sniffing or `image-rendering`; no real icon
  embeds JPEG or WebP, and rotated or skewed pictures are not compared with
  resvg.
- **Attributes:** an invalid value of an element's own attribute
  (`gradientUnits`, `spreadMethod`, a shape's `x="1em"`) refuses the file where
  browsers take the default.
- **Text:** no `textPath`, `tref`, `textLength`, `rotate`, vertical writing,
  baselines, decorations, variants, stretch or variation axes but `wght`,
  synthetic bold or italic, wrapped text, text in clip paths, colour glyphs, or
  a face cache across decodes.
- **Shaping:** `direction: rtl` and `unicode-bidi` are refused (needs the chunk
  level from `direction`, swapped anchors and explicit levels); clusters come
  from bidi classes, so a spacing mark or ZWJ sequence can split across faces
  ([dependency calls](dependency-calls.md)); no `xml:lang` or feature control;
  positions inside a cluster are ignored.
- **Not tested:** a variable face's `wght`, the character cap through an
  embedded SVG, system fonts on Windows and macOS, a real complex-script font.
- Not tested: `vector-effect` inside a mask or under a filter.
- Markers, patterns, `symbol`, nested `svg`, `switch`, blend modes and
  animation; GTK's librsvg as a second reference.
