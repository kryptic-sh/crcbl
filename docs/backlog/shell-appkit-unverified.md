# AppKit window paths that no run has exercised

2026-08-23

CI's `appkit_session` runs with one display and passes.

- Borderless on a named monitor is checked by construction only, with one
  display.
- No test performs a real drag and drop. Only `public.file-url` is read;
  promised files need a seam decision on the destination.
- The sign of horizontal scroll is unchecked (no trackpad; not checked since
  2026-08-23).
- No test watches the window and layer reference counts for a leak.
- The `NSTrackingArea` test accepts either `PointerFocus` or `PointerMotion`, so
  it does not show which arrives.
- `CrcblView`'s type encodings are not exercised, and `injection_skipped` has
  not run in CI.

The fullscreen key, the pasteboard prompt and input methods are in
[platform coverage](shell-platform-coverage.md) and
[input method gaps](shell-input-method-gaps.md).
