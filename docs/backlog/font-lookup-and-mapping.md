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
