# Touch: missing backends, two seam fixes and no real phone

2026-08-31

`ShellCaps::TOUCH` is set by the web, Win32 and headless shells only (`caps.rs`
asserts Wayland does not), so on a Linux tablet the console button and
`TouchKeyboard` never appear. The work is `wl_touch`, XInput2 and `NSTouch` in
`crcbl-shell`. A mouse deliberately does not substitute. Android is the
[android](../plan/android.md) plan.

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

**The web shim still carries two pointer fixes the seam should own** (decided
2026-09-06): a release that arrives with a leave, and a cancel naming
`button: -1` (`shell.js`' `heldButton`); move them into `crcbl-shell`'s
handling. With them, `ShellEvent::Touch` gains `primary`, which the loop now
re-derives.

- A mouse click on the drawn pause button is swallowed and does not pause
  (Escape does).
- Horde's start line says "WASD to move" on a phone.
- **Nothing has run on a phone:** `touch-action` and the gestures are checked in
  Chromium's emulation only (not checked since 2026-08-31).
