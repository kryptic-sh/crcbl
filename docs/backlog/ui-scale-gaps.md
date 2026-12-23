# UI scale: what is left

2026-09-28

`DrawList::set_scale` and `[engine.video] ui_scale` shipped for EW.

- `apps/options` has no `ui_scale` row; a hosted settings screen requests the
  change through `HostedGame::take_pending_change`.
- The browser build at a `devicePixelRatio` above one is unverified.
- At a fractional factor the logical extent rounds each axis to a whole logical
  pixel, so an edge can sit up to half a logical pixel off the window's.
