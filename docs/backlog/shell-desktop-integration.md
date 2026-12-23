# Idle inhibit, URL opening, window icon and tearing

2026-10-30

- **Only Win32 stops the display sleeping** (`Shell::set_idle_inhibit`): Wayland
  `zwp_idle_inhibit_manager_v1`, X11 `XScreenSaverSuspend`, macOS
  `IOPMAssertionCreateWithName` and the web's Wake Lock are not wired. A
  gamepad-only player gets the screen blanked. P1, small.
- **Only Win32 opens a URL** (`Shell::open_url`): portal `OpenURI` or
  `xdg-open`, `NSWorkspace openURL` and `window.open` are not wired. No test
  runs the real `ShellExecuteW` call (none may open a browser). P2, small.
- **No runtime window icon on Wayland, X11 or AppKit** (`_NET_WM_ICON`,
  `xdg-toplevel-icon-v1`, `setApplicationIconImage`); Linux shows one only from
  an installed `.desktop` file. P3.
- **No `wp_tearing_control_v1`**, so immediate present mode never tears on
  Wayland. P3.
