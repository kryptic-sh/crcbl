# Text input and drag-value: what is not built

2026-10-26

`Ui::text_input` and typing into a drag-value are built. Left:

- No undo, no progressive scroll while dragging past an edge, no on-screen
  keyboard for a field (`TouchKeyboard` serves the console only), and a path
  field does not select just its last segment.
- A masked field's word moves and word deletes run on the real text, so
  Ctrl+arrow in a password stops at hidden word edges; browsers treat the value
  as one word. Not decided.
- An input method's segment styles (the clause being converted) are reported by
  no backend.
- **Console fallback faces:** a wide (East Asian) character takes one bitmap
  cell, where a terminal gives two (changes `FontAtlas::text_width`, its callers
  and the caret stops).
- A drag-value evaluates no expression (`2*3`), has no unit suffix, no snapping
  to `step` while dragged and no fine or coarse modifier.
- Untested: parsed-font caret placement has no golden; the field's clipboard and
  IME commits were never driven through a real X11, Wayland, Win32 or AppKit
  window (the shells' own clipboard tests are separate). The Mozc run of
  2026-10-26 on Wayland is the one real input method tried.

Input method gaps in the shells are
[their own item](shell-input-method-gaps.md).
