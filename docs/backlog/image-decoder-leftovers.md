# crcbl-image: decoder and lookup leftovers

2026-11-26

- No crcbl-ui test holds colour glyph bitmaps (`png::decode_stored`) to stored
  pixels; it needs an sbix or CBDT fixture with an `eXIf` PNG (fontTools, not
  installed).
- Orientation is stricter than Pillow (first Exif `APP1` only, `eXIf` only
  before `IDAT`, only a single `SHORT`); whether that matters is not decided. A
  quarter turn holds two buffers and is not timed.
- `decode_as_stb_image` is 2–3% slower on baseline and 6–10% on noisy
  restart-heavy and 100-scan files since the work bound, about half of it the
  made-up-bit counting in `jpeg/stb/stream.rs`. Profile when stb speed matters.
- No libwebp fixture uses more than one prefix-code group, so the group remap is
  pinned only by a synthetic test. A distance symbol past a 40-symbol alphabet
  is refused where libwebp may ignore it (read `ReadHuffmanCode` first).
- The WebP fixtures filter only raw alpha and never use eight partitions or
  another encoder; no 32-bit target runs these tests.
- Theme lookup is not tested against installed themes in CI (its Linux runner
  has only `hicolor`).
- Nothing decodes from a path, and `crcbl-sprite` and `crcbl-golden` load PNG
  themselves (the [image without crates](../plan/image-without-crates.md) plan
  decides).
- The SVG filters carry their own sRGB transfer functions beside
  `crcbl_core::srgb`, since `crcbl-image` does not depend on `crcbl-core`
  (`crcbl-golden`'s copy is deliberate).
