# Particles: the GPU-resident system of plan 20

2026-08-27

`crcbl-vfx` is the CPU staging of [plan 20](../plan/20-particles.md) (rules
there): the pool layout, `RangeAllocator`, `pcg3d` randomness, the modifier menu
and a CPU `ParticleSystem`. Unbuilt: spawn and update in compute, the alive
count feeding indirect draws, billboards, flipbooks, soft particles, ribbons and
their vertex history, depth collision, the depth-bin sort, the per-bucket draw,
and the RON effect asset with its bake and hot reload. Mesh particles work on
the instance path (`apps/sparks`). The move keeps determinism: a particle is a
hash of seed, index and stream. `docs/plan/33-decals.md`'s impact VFX assume it.

**Menus.** `Shape` is `Point` and `Cone` (no sphere, hemisphere, box, ring or
mesh surface; the last needs geometry-pool access at cook). `Modifiers` has
gravity, drag, size and colour over lifetime (no curl noise, vortex, attractor,
repulsor or orbit), no distance-scaled emission. The only VFX debug section is
sparks' own (live, pool, per-effect counts and clamps): the engine offers none,
and there is no GPU time, freeze/step or overdraw view.

**A consumer waiting (2026-10-16):** EW's smoke grenades are opaque grey puff
instances; alpha-blended billboards with soft depth fade would replace them. EW
has not asked yet.

**Undecided, for when the passes are written:** whether retirement stays
`ParticlePool::move_slot`'s swap or becomes the plan's freelist compaction, and
where `Curve` and `Gradient` become 1D LUTs. Per-particle colour is most likely
a billboard vertex attribute; widening `GpuInstance` instead moves its stride
and every golden. The asset needs serde derives on the effect types, a RON
reader through `AssetSource`, then reload.

`RangeAllocator` fragments under many short-lived effects; `PoolStats` shows it
and only soundness is tested, not occupancy. The plan's compaction is the
answer, not a CPU one. The sample's own list is
[sparks](sparks-unbuilt-scope.md).
