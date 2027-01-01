# `WindowState::visible` is true before an X11 window is mapped

2026-09-02

`visible` is documented as "mapped and not minimized", but `X11Shell` seeds it
from `WindowDesc::visible` and only `handle_map` replaces it, so it reads `true`
from the first pump. `Session::window` in `x11_e2e/harness.rs` therefore waits
for nothing before `settle`, and window-manager tests pass only because their
own work takes long enough. Confirmed on a real X server.

The fix is an answer for the whole seam: Win32 and AppKit ask the system,
Wayland has no map event and records intent (`set_visible`'s doc, whose "closes
when the swapchain lands" is out of date), and `HeadlessShell` echoing the
request is right there. X11 should read `false` until `MapNotify`.
