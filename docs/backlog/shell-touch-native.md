# Touch: no contact on Wayland, X11 or AppKit

2026-08-31

`ShellCaps::TOUCH` is set by the web, Win32 and headless shells only (`caps.rs`
asserts Wayland does not), so on a Linux tablet the console button and
`TouchKeyboard` never appear. The work is `wl_touch`, XInput2 and `NSTouch` in
`crcbl-shell`. A mouse deliberately does not substitute. Android is
[plan 54](../plan/54-android.md).

**Never seen on real glass:** `CONSOLE_HEIGHT_FRACTION` and
`KEYBOARD_HEIGHT_FRACTION` leave a strip of game between them, and the CONSOLE
button covers the log's top-right corner (the only way a finger closes it). Both
are claims from arithmetic.

**Keyboard:** no PASTE cap (it needs one; inert on the web until
[the clipboard](web-clipboard.md) works). Shift is a plain toggle, not a
one-shot latch: chosen for `bind`'s `KeyF` spelling; revisit if someone types
prose.

**Win32 touch has met injected contacts only:** a real digitizer's timing, palm
rejection, whether an edge swipe arrives as `Cancelled`, and press-and-hold are
untested (not checked since 2026-10-23).
