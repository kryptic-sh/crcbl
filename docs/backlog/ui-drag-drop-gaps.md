# Drag-drop: scrolling, multi-select, outside a grid and real fingers

2026-10-06

`crcbl_ui::grid_drag` drags on all four devices; its module docs hold the
decisions and the [inventory](../plan/inventory.md) plan the unbuilt list.

- **Not built:** auto-scroll at a scrolling grid's edge (a carry cursor moved
  outside a `GridWindow` lands unseen), multi-select and cross-window drags,
  sources and targets outside a `CellGrid` (the plan's ghost subtree, outliner
  reparenting, curve handles; the editor's asset drag is its own code),
  `ui_next`/`ui_prev` between grids, and `:drop-ok`/`:drop-bad`.
- **Breach offers no contacts**, so a phone gets the pointer's drag, not the
  long press; shard's rule for telling a finger's pointer echo apart could be
  adopted.
- **No real finger has driven a drag.**
- A drop whose origin would land off the top or left edge is refused with no
  reason shown.
- Untested at the app level: a command the kit refuses after the panel predicted
  it would land, and the pad path through the loop's polling.
- Shard tells a finger's pointer echo apart by fingers down, resting on a
  backend sending the echo no earlier than the contact: read, not watched, and
  not checked for Win32, Wayland or AppKit touch. A hybrid device's mouse press
  while a finger is down is dropped as an echo.
