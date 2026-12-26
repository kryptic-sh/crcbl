# Alpha-mask and double-sided materials: what is not built or drawn

2026-09-05

`BLEND` is flattened to opaque until the [transparency](../plan/transparency.md)
plan.

- **Decided 2026-09-06, not built:** the bucket table is rebuilt in
  `begin_frame` when the set of live `(mesh, mode)` pairs changes; its first
  caller is the first scene with foliage.
- A material rewritten after its instances are placed does not re-key them (a
  cutout would cast a solid shadow). No public route rewrites one; when one
  appears it wants `rekey_instances`.
- `ForwardRenderer::level_buckets` names the first mode's run only.
- Never drawn: a double-sided or masked multi-cluster DAG (does the chosen cut
  agree across paths?), a curved or edge-on double-sided shell (acne), and a
  double-sided surface lit by a punctual light.
- A masked material in a probe volume is checked as shader text only; the
  fixture is `Scene::Probes` with `Scene::AlphaMask`'s plate, read under the
  hole.
- Under `TILING_PHYSICAL` both faces share one projection, by choice; no scene
  pairs them.
