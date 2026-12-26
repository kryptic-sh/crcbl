# The query world does not see all the solver sees

2026-10-01

Turned boxes and capsules reach queries; left:

- `add_plane` is solver-only, so rays and sweeps pass through planes; the query
  world keeps its own tree beside the contact broadphase's two, and folding them
  is its own piece of work.
- An upright capsule swept against a turned box or capsule stops a little short
  (conservative advancement). Exact forms: the segment against the grown box's
  hexagonal prism, or against the two cores' sum.
- `overlap_aabb` reports a sphere or capsule by its bounds; a turned box's test
  can read a sliver gap as touching.
- `add_turned_capsule` is crate-private; export it for whoever first wants a
  turned capsule in a world they build.
- A scene `Body` cannot say it is a capsule or a hull, and its inertia is its
  box's about the box's centre, not the mesh's distribution.
- Not observed by any test: tie-breaking two parts of one compound in the
  closest sweep (an equivalent mutation), `follow`'s comparison with the stored
  numbers, a windowed play of a tipping block or a shipped tumbling `Mesh`.
- Sphere overlaps: horde's `separation_push` could read the hit (it would change
  hashes; not done). Untested through the world: a sphere deep behind a mesh
  triangle, a compound of turned parts, and the hull arms.
- `ClientQueryWorld`, built 2026-10-06 (declined options in its docs): no sample
  feeds it replicas (puppet's statics only), only `SectorId::ZERO`, a shape
  change is not followed, and the [player kit](../plan/player-kit.md) plan's
  camera-boom extras are not built.
- No overlap query takes an entity: a caller passes a centre and radius and
  leaves itself out with `collider_of` and `QueryFilter::excluding`.
