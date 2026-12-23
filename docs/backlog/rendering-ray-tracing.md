# Ray tracing: the acceleration-structure seam and P7C

2026-08-27

`crcbl-hal` has `Features::RAY_QUERY` and `ACCELERATION_STRUCTURE` and nothing
else: no structure resource, no build or refit verb, no `Capability::RayQuery`,
no BLAS bake or TLAS refit, no ray-tracing shader. `docs/plan/ROADMAP.md` marks
P7C paused. Whether it is worth building next is open: with `crcbl-dx12` and
`crcbl-mtl` deferred it would reach Vulkan hardware only.

**The seam, as outlined 2026-09-06** (what `VK_KHR_ray_query`, DXR 1.1 and
Metal's `intersection_query` share): a two-level acceleration-structure resource
with frame-retired destruction; separate build and refit encoder verbs;
`Capability::RayQuery`, with a permanent `ApiAbsence` on WebGPU; inline ray
queries from compute only. Excluded: ray-tracing pipelines, hit groups and the
binding table. It comes after
[blended transparency](../plan/53-transparency.md).

**P7C** (`LightingPath::RayTraced`) replaces the raster GI probes, SSR, the
whole shadow path and GTAO with traced ones, keeping one material table, BRDF
and tonemap (rules in [rendering notes](../notes/rendering.md), the 44-lighting
and 45-shadows records). A BLAS per mesh at bake or load, a TLAS refit per frame
from the cull pass's instances, `GpuInstance::CASTS_NO_SHADOW` masked from
shadow rays. Tests owed: a golden per path for every scene, and a human pairwise
comparison, not a tolerance.

Waiting on it: P7C, sundial milestone 5, alcove's ray-traced rung, a ray-traced
mirrors rung, lantern's both-paths comparison, and the
[traced probe updater](rendering-probe-traced-updater.md).
