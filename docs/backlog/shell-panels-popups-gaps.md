# Panels and popups: what is missing or unverified

2026-10-15

For lyr and pikr.

- **Win32:** a killed process keeps an appbar's space until Explorer restarts; a
  crash-safe `ABM_REMOVE` is owed. What Explorer does with `ABM_ACTIVATE` is
  unverified. A passthrough popup is not click-through over another program.
- **AppKit:** `orderFront` after the first frame (flash on map); whether
  `orderFrontRegardless` keeps a never-key bar visible over other apps; a
  grabbing popup reports no `FocusRefused`; `Escape` dismissal is type-checked
  only.
- **Wayland:** a click on the program's own window does not end a grab, unlike
  Win32 and AppKit; no seam rule is chosen. A stale configure can bounce a
  panel's size (old, new, old) after a resize; reasoned, not reproduced.
- **Wayland unverified:** the request order on NVIDIA's WSI (`WAYLAND_DEBUG=1`
  on lyr), holding a resizing configure's ack, present failures after a batch
  went out, presenters off the shell's thread.
- **X11 panels and popups:** a strut on an inner monitor edge reserves nothing,
  two reserving panels on one edge overlap, exclusive keyboard is not enforced,
  a popup does not follow its parent, a grabbing popup does not restore pointer
  capture, nested grabs are untested.
- **Untested:** `set_panel`'s trait default, a new layer on layer-shell 1, a
  Win32 appbar changing edge or registering late, the appbar rebuild mutants;
  `set_panel`'s Win32 and AppKit halves run only in CI.
- Closing a panel on a click on the empty desktop: lyr gets it on Hyprland from
  the exclusive keyboard, not on sway (`lyr/docs/surfaces.md`); nothing is asked
  of crcbl.
