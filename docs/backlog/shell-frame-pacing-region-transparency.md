# Frame pacing, input region and transparency: gaps

2026-10-17

- **Pacing:** `_NET_WM_FRAME_DRAWN` and DWM's clock are not built; whether a
  FIFO present blocks on a dark output on X11 or Win32 is unknown. X11 and Win32
  answer a request end to end (`a_frame_is_answered_at_the_next_pump`); AppKit
  has no test of `request_frame` at all. A held frame still runs the draw half
  (`HostedGame::draw`, menus, overlay) and skips only the present, since
  `draw_menu` carries state the game reads. A capability saying a present
  reaches the window (`SurfaceCaps`) was deferred. The engine loop requests
  before the bundle's frame, not between acquire and present.
- **Input region on Win32:** whether a region clips a DirectComposition window
  or keeps a captioned window's frame is unverified; the frame band is stale
  during a drag-resize; the `Resized` and `set_mode` rebuild mutants were never
  run.
- **Transparency:** no test reads back what DWM or the macOS window server
  shows; DWM's corner and border attributes are not asserted; neither desktop
  wiring mutant was run.
- The web could honour transparency (`crcbl-webgpu` offers `PreMultiplied` on a
  canvas) if the web shell set the cap; nobody has asked.
