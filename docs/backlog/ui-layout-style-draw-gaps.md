# UI layout, styles and drawing: what is not built

2026-09-24

From UI rungs 1 to 4. Each waits for a caller.

- **Layout:** no `z-index` or stacking contexts (paint order is tree order, bar
  pop-up layers), no custom-draw spans, no block layout (`display` is `flex` or
  `none`). Outside the fixture corpus: the four flex fixtures with `<text>`
  leaves and the two unrounded ones.
- **Styles:** no `inherit`, `!important`, `font` shorthand, or relative units; a
  block left open at the end of a file is not reported; an invalid `var()` warns
  again after each trim or reload; a half-written stylesheet that happens to
  parse is untested.
- **Drawing:** a rounded block with uneven border widths paints them all at the
  top's; image quads are sharp-bilinear only (wrong for photos) and not snapped
  to pixels, so a fractional position crawls; `ImageAtlas` is one page and
  evicts only `register_evictable` images (colour emoji; a `register`ed one
  stays until `unregister`), and batching by stacking context and texture is not
  done; `sharpen` is written in both `sprite.slang` and `ui.slang` for want of
  an include path. `GlyphAtlas::evict_for` breaks `last_used` ties by `HashMap`
  order, so two atlases can place the same glyphs differently. The GPU glyph
  pages are all allocated at start-up (`GLYPH_MAX_PAGES`), since a WebGPU
  texture cannot grow in place.
- **Fragment cost:** the UI fragment stage samples both atlases and evaluates
  the rounded-rectangle distance for every fragment (lavapipe `ui-composite`
  0.050 to 0.087 ms on breakout's menu). Skipping them for solid and glyph
  fragments under WGSL's uniform-control-flow rule was not tried.
- `ReadoutPanel` builds a fresh `Ui` on every call (about 17 us against 4.3 us
  persistent) because its API is `Copy` and `const`, and it cannot take an
  application stylesheet. No sample golden draws one.
