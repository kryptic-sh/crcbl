# Navigation grids: what EW's ports left

2026-10-19

Raised by EW; it works round the first three game-side.

- **Requested by EW: keep connected regions in `SpanGrid`**, so `plan` and
  `plan_toward` refuse an unreachable goal without a search. EW's `SpanRoutes`
  (`game_ai_route_regions.rs`) does it game-side: a region joins every floor
  within a climb of one in its eight neighbouring columns. `plan_toward` also
  plans again inside itself, so a goal apart from the start still searches the
  start's region. A region can be coarser than what walks join, so some
  unreachable goals are still searched.
- **`nearest_walkable` can snap to a floor the start cannot reach**, such as the
  far side of a door's thin open leaf. Preferred fix if asked: consider only
  candidates reachable from the start through unblocked raw (pre-erosion) cells.
  Declined: returning several candidates, which pushes the check onto callers.
- **Erosion can leave a route up to half a cell closer to a wall than
  `NavAgent::radius_m`**, because each column is probed at its cell centre.
  Engine-side fix: probe or erode against solids anywhere within a cell.
  Declined: widening the radius by half a cell, which closed stairs.
- **Not built:** tiles (one build covers one region), headroom between columns
  on a link, dynamic obstacles, and a per-cell toggle on `GroundGrid`, which is
  not requested: EW's doors shipped on 2026-09-29, and since `462c3c27` EW
  rebuilds the grid when a lock changes (`apply_route_locks`).
