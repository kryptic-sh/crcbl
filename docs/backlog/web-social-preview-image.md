# The published site has no social preview image

2026-08-02

`web/templates/layout.html` sets no `og:image`, so a link to `crcbl.kryptic.sh`
unfurls with no picture. What the picture is, is the owner's call:

- **A rendered demo frame.** Shows what the engine does; goes stale as the demo
  changes unless it is rebuilt.
- **A wordmark.** Never stale; says nothing about the engine.
- **A card per demo page.** The most useful link previews, and one image per
  page to keep.

Whichever it is, bake it from a committed source, as `menu.crpix` is baked.

Recommendation: one rendered frame for the whole site, because it shows the
engine for the cost of one image (a recommendation, not an answer).
