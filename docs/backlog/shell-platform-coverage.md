# Platform paths no test or machine has run

2026-10-16

- **FreeBSD** compiles (CI runs clippy) and nothing has run on it: `dlopen`
  names, evdev keycodes and numeric constants are unchecked. A VM job would
  cover it.
- **macOS window half:** `appkit_session` covers the seam, not what a sample
  does with it: F11, drag and drop and the pasteboard prompt. That target takes
  the desktop while it runs. No run is recorded of a sample or the editor in a
  window on Metal.
- AltGr in the web shell is unverified on a real keyboard.
- Monitor hot-plug and panel focus on Win32 and AppKit have no test.
- No test types an AppKit dead key (`appkit_session` marks the accent itself).
- The mixer and fonts have their own items.
- `shortcut_keysym` is run end to end only on US-style keymaps (no
  `caps:digits_row`, `caps:shiftlock` or non-Latin layout), and nothing tests
  the seed sync in `Keymap::assemble`, where X11 starts with Caps Lock on.
- Win32's granted foreground path for an `Exclusive` panel was seen from a
  hotkey launch (pikr, 2026-11-04); a launch from a foreground terminal has not
  been checked.
- Whether a real touchpad's scroll keeps its finger source under Hyprland (the
  virtual one does not), which decides whether lyr and pikr see pixels or
  detents. Scroll the sandbox by hand with `WAYLAND_DEBUG=1`.
- The sandbox passes of the e2e harness run on sway only; the Hyprland job runs
  the shell suite.
- Win32's title-bar icon from the executable has not been seen, nor a caption on
  a scaled monitor (EW's request).
- Win32 `make_foreground`'s zero mouse move has not been run locally from a
  background shell, the case it fixes.
- Wayland's `MAX_REPEATS_PER_PUMP` never binds, so no test can show it working.
- **Nobody has watched a confined pointer** stop at the edge and come back on
  focus loss: `cargo run -p breakout` windowed settles it.
- A pen does not take the browser's lock, by decision; on a hybrid device, a
  touch while a mouse holds the lock reports a zeroed position (not reproduced;
  releasing the lock on a contact is the candidate fix).
- No Windows or macOS CI run opens a sample in a window: F11 is pressed at the
  Linux sandbox only, and `tools/run-samples-windowed.ps1` runs by hand
  ([why](../notes/ci.md)).
- The hand-declared Win32 structure layouts are witnessed on x64 only, the one
  Windows target CI builds.
- Win32 raw absolute input from a real absolute device (a tablet, remote
  desktop) and in the `MOUSE_VIRTUAL_DESKTOP` space has never run, nor a real
  Forward button (not checked since 2026-10-23).
- Nobody has pasted files the engine copied into an Explorer window (not checked
  since 2026-10-23).
- A window manager that shrinks a client or ignores its size is not exercised,
  and where one moves an X11 window whose head is unplugged is unasserted.
- No test reads a fullscreen frame's pixels: every mode check is a log line or
  the compositor's tree.
