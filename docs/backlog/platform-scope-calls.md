# Platform scope: iOS, web Caps Lock, AppKit seams, the emoji golden

2026-10-16

- **iOS is neither planned nor declined.** `docs/notes/backends.md` lists Metal
  for "macOS, iOS" and the roadmap names iOS; `crcbl-shell` has no UIKit backend
  and no plan. Options: plan it; decline it. Recommendation (not an answer):
  decline for now, so the platform table stops implying support.
- **`shortcut_keysym` on the web still has Caps Lock applied** (asked for by
  dsplr), so `Ctrl+R` with Caps Lock reads as `R`. Options: the Keyboard Map
  API, Chromium only and unshifted only; leave it. Recommendation (not an
  answer): leave it, because `getLayoutMap()` cannot answer `Ctrl+Shift+R`
  either. Swapping case on `CAPS_LOCK` is wrong on `caps:digits_row`.
- **AppKit has no input region**, so `set_input_region` is validated and ignored
  there. Options: toggle `ignoresMouseEvents` from a global pointer monitor (a
  frame late); rely on clicks passing a transparent pixel (never checked for a
  `CAMetalLayer`); leave it. Recommendation (not an answer): leave it until a
  caller needs it; `ShellCaps::INPUT_REGION` is already clear.
- **AppKit frame pacing for lyr** (`FRAME_CALLBACK` clear). Options: a display
  link or the occlusion state calling back into the shell; leave `FrameReady` at
  the next pump. Recommendation (not an answer): leave it until lyr needs pacing
  on macOS.
- **A colour glyph in a GPU golden** needs a font the published `crcbl` crate
  can include. Options: a second copy of the emoji fixture (about 1.2 KB); a
  public `crcbl-ui` constant, as `SANS_TTF` is. Recommendation (not an answer):
  the second copy with a test that it matches, because test data then stays out
  of the public API.
