# Scene API and cluster DAG: what no device or test reaches

2026-08-13

- **A removed instance's slot keeps its LOD history:** `add_instance` reuses it
  and `group_state` is zeroed only at build, so one frame is selected against
  another object's history (never a wrong cut). Clearing it takes GPU work in a
  frame. Whether the pop is visible is not measured.
- **`add_instance` cannot refuse a DAG the device cannot draw** (mesh shaders
  without task shaders emit every level): its only error is a full pool. Callers
  ask `ForwardRenderer::selects_levels`; nothing checks that they do, and no
  test places a DAG instance on that device shape.
- `Capacities::lights` has no test of overflow.
- **`two_dags.rs` leaves out:** which groups the second DAG's records name (it
  copies the first), a golden of the two patches, and two DAGs of different
  shapes.
- DAG shape: group radii compound faster than a model grows, so levels 2–6 have
  little spatial discrimination; the top three levels report one error, so no
  budget selects them apart.
- The cook's load-time cost is not measured (time `cook-clusters`).
- **Runtime `add_mesh`** on the renderer is deferred until something adds a mesh
  to a running renderer, such as world streaming (EW asked 2026-10-17 and did
  not need it). Material templates are the
  [material authoring](../plan/material-authoring.md) plan's.
