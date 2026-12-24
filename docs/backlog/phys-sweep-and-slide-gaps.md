# Candidate sweeps and slide contacts: what they do not answer

2026-10-01

Asked by EW; `move_and_slide_into`, `move_lying_into`, `sweep_sphere_all` and
`sweep_capsule_all` shipped.

- **One hit per collider**, so a floor and a wall in one triangle mesh hide each
  other. It needs a mesh sweep that collects every triangle and a hit type with
  the triangle index; wait until EW reports it with mesh levels.
- **No exits, and no second touch of one collider.**
- **Curved paths: entry only.** `sweep_capsule_arc` and `_where` answer contact
  on a constant-acceleration path since 2026-10-06 (EW uses them;
  [simulation notes](../notes/simulation.md)), for a capsule only. Open: exits,
  and moving walls, which need the collider's own motion in the query; tilted
  and curved walls are not validated against game fixtures. A slide loop that
  re-integrates after each clip would change movement; nobody has asked.
- `query::ray_vs_aabb` given a zero direction, which `Ray` rules out but does
  not refuse, from inside a box returns a NaN point; a NaN box corner into
  `sphere_overlap_vs_aabb` is untested. Both read, not run.
- **No candidate form of rays or lying-capsule sweeps**, and rays still break
  exact ties by broadphase order.
- **A capsule started overlapping a slab where it meets a wall** reports no fall
  for about five ticks while it depenetrates. Not investigated.
- **No grid scan** of a lying body or a mesh against the slide's skin back-off,
  as `no_start_falling_into_the_corner_hangs_on_the_turned_face` does for an
  upright one; `skin_tests.rs` covers single cases.
