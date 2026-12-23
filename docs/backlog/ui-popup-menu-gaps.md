# Pop-ups, drop-downs, tooltips and context menus: what is left

2026-10-03

The decisions are in [the tooling notes](../notes/tooling.md) and
`crcbl_ui::tree`'s module docs (`popup.rs`, `tooltip.rs`,
`widgets/context_menu.rs`). Deferred, none requested:

- Submenus do not open on hover (wants Windows' show delay and an answer to the
  diagonal move into the submenu).
- No Control-click as the secondary press on macOS, no long press on touch, no
  pad button for `ui_menu`. AppKit has no menu key, so a Mac has Shift+F10 only.
- A capped list covers its anchor, where a Windows combo box sizes it to the
  room on the side it opens toward.
- Typeahead takes no Backspace and no space inside a prefix.
- A `Jump` (Home, End) never reaches an engaged widget, such as a slider.
- A tooltip wider than the viewport is clipped, not wrapped.

Unverified:

- No golden builds a pop-up, tooltip or context menu, so `default.css`'s rules
  for them are read by no test, and nobody has looked at one on a device.
- Not tried on a device: Shift+F10 on Win32, the menu key on X11 and Wayland, a
  right-click on the browser canvas, typeahead through a real shell's
  `TextCommit`s or with an input method composing.
- Untested: nesting deeper than one, a menu inside a scrolled block, Page Up and
  Down in a menu, the wheel over a capped menu, a pop-up opened from inside a
  modal, gamepad input, the editor's Escape with the unsaved bar over an open
  drop-down; for tooltips, an anchor in a closing pop-up or built
  `display: none`, nested askers, accept dismissing and the play strip's through
  the loop.
