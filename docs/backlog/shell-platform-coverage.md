# Platform paths no test or machine has run

2026-10-16

- **FreeBSD** compiles (CI runs clippy) and nothing has run on it: `dlopen`
  names, evdev keycodes and numeric constants are unchecked. A VM job would
  cover it.
- **macOS window half:** `appkit_session` covers the seam, not what a sample
  does with it: the F11 pass (its input injection is skipped there), drag and
  drop and the pasteboard prompt. That target takes the desktop while it runs.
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
