# Gamepads: no real controller, and what no backend does

2026-09-23

The seam and four backends (XInput, evdev, GameController, web) are built; the
quirks are in their module docs.

- **No real controller has been through any backend.** Unchecked:
  GameController's `buttonHome` (macOS may claim it) and hotplug beside the
  AppKit pump (its getters and linkage are held by the macOS CI job, which runs
  `every_path_names_real_getters`), the Web Gamepad's Firefox and Safari ids,
  evdev's face split and `hid-steam` behaviour, XInput positions and
  reconnection.
- A node evdev cannot open (no `uaccess`) is skipped silently; only the web
  source logs connects.
- **Unbuilt:** rumble and haptics on every backend, XInput's Guide button, a
  d-pad composite, **per-player device assignment** (every pad drives every
  binding, so opposite d-pads cancel). Keyboards and mice are told apart on
  Win32 and Wayland only, with no test of a second seat.
- A game that queues pad events after `begin_tick` can lose the focus-loss
  release; `MenuPump` ignores `ui::NEXT`/`PREV`; the editor's `ui::MOVE` rebind
  drops the stick.

Windows' other pads are [their own item](input-gamepads-beyond-xinput.md).
