# Windows sees only XInput gamepads

2026-10-30

DualSense, DualShock 4 and Switch Pro pads are invisible on Windows unless Steam
Input translates them, and every pad reports `PadKind::Xbox`; there is no
Windows.Gaming.Input, GameInput or raw HID path. Builds on the `GamepadEvent`
seam, `engine::PadSource` and `xinput::skip_steam_virtual_pads`'s vendor probe.
P2, P1 off Steam.
