# System fonts: lookup and mapping gaps

2026-10-16

- **macOS should use CoreText**: matching also finds the fonts macOS downloads
  on demand, and its cascade list is the system's fallback order where
  `macos.rs`'s `DEFAULTS` is fixed.
- **Variable fonts:** `FontMatch::read` and `crcbl-ui` give the default
  instance; the instance-bit mask is unproven (CI has no variable font).
- **Windows:** a font whose registry name shares nothing with its family is not
  found; `REG_EXPAND_SZ` values are skipped.
- Linux without `libfontconfig.so.1` is not exercised end to end; FreeBSD is
  compiled, never run.
- **A collection face is copied, not parsed in place** (Noto CJK: 16.4 MB
  private dirty). Parsing in place needs a face index in `FontData`,
  `from_index` at every site, and a decision on what public `Font::data()`
  returns (breaking). `crcbl-image`'s SVG text still calls `read` where `map`
  would do.
- No sanitizer covers the `unsafe` in `bytes::map` or `windows::final_path`;
  `from_system_lazy`'s mapping is not observed by a test.
- **App fonts and the `parsed-font` feature:** only the first non-built-in
  family name of a list is kept (`NodeStyle::family_name`); `line-height` is
  ignored for bitmap spans and takes no percentages; a shelf emptied by eviction
  keeps its height; `FontFamily` is not `#[non_exhaustive]`, so feature
  unification can break an exhaustive match; each codepoint past Latin-1
  re-opens the font for its cmap on every `Font::glyph_id`; a legacy `kern`
  table without GPOS is untested. The warning for a family nothing is registered
  under names the span's selector, not the family (`FamilyName` is a hash), and
  the one for `sans-serif` in a build without `parsed-font` does not name the
  feature. No registered real TTF has had its pixels checked.
