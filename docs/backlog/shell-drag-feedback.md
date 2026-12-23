# No feedback while a drag is in the air, on any backend

2026-08-31

There is no `ShellEvent` for a drag's position, so nothing highlights until the
drop. X11 computes it on every `XdndPosition` and throws it away; `win32/dnd.rs`
(which uses `WM_DROPFILES`, not `IDropTarget`) and Wayland are as silent. It
needs a `DragOver`-shaped event carrying window, position and whether the
payload is acceptable, then a use in each backend.
