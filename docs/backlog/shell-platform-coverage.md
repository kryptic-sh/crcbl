# Platform paths no test or machine has run

2026-10-16

- **FreeBSD** compiles (CI runs clippy) and nothing has run on it: `dlopen`
  names, evdev keycodes and numeric constants are unchecked. A VM job would
  cover it.
- Monitor hot-plug and panel focus on Win32 and AppKit have no test.
- No test types an AppKit dead key (`appkit_session` marks the accent itself).
- The mixer and fonts have their own items.
- `shortcut_keysym` is run end to end only on US-style keymaps (no
  `caps:digits_row`, `caps:shiftlock` or non-Latin layout), and nothing tests
  the seed sync in `Keymap::assemble`, where X11 starts with Caps Lock on.
- Win32's granted foreground path for an `Exclusive` panel was seen from a
  hotkey launch (pikr, 2026-11-04); a launch from a foreground terminal has not
  been checked.
- Wayland's `MAX_REPEATS_PER_PUMP` never binds, so no test can show it working.
