# Ray tracing: the acceleration-structure seam and P7C

2026-08-27

`crcbl-hal` has `Features::RAY_QUERY` and `ACCELERATION_STRUCTURE` and nothing
else: no structure resource, no build or refit verb, no `Capability::RayQuery`,
no BLAS bake or TLAS refit, no ray-tracing shader. P7C is paused. Whether it is
worth building next is open: with `crcbl-dx12` and `crcbl-mtl` deferred it would
reach Vulkan hardware only.

**The seam, as outlined 2026-09-06** (what `VK_KHR_ray_query`, DXR 1.1 and
Metal's `intersection_query` share): a two-level acceleration-structure resource
with frame-retired destruction; separate build and refit encoder verbs;
`Capability::RayQuery`, with a permanent `ApiAbsence` on WebGPU; inline ray
queries from compute only. Excluded: ray-tracing pipelines, hit groups and the
binding table. It comes after [blended transparency](../plan/transparency.md).

**P7C** (`LightingPath::RayTraced`) replaces the raster GI probes, SSR, the
whole shadow path and GTAO with traced ones, keeping one material table, BRDF
and tonemap (rules in [rendering notes](../rendering.md), the
[lighting](../rendering.md#what-the-deleted-lighting-plan-left-behind-2026-09-24)
and
[shadows](../rendering.md#what-the-deleted-shadows-plan-left-behind-2026-09-24)
records). A BLAS per mesh at bake or load, a TLAS refit per frame from the cull
pass's instances, `GpuInstance::CASTS_NO_SHADOW` masked from shadow rays, and a
`crcbl as stats` readout of the structures. Tests owed: a golden per path for
every scene, and a human pairwise comparison, not a tolerance.

Waiting on it: P7C, sundial milestone 5, alcove's ray-traced rung, a ray-traced
mirrors rung, lantern's both-paths comparison, and the
[traced probe updater](rendering-probe-traced-updater.md).

**What lantern owes for milestones 2 and 3** (RT shadows and AO; RT reflections
and GI with side-by-side and A/B-flip modes): BLAS built at bake and TLAS refit
per frame from the cull pass's instances, with both costs on the panel; a golden
per
[render features](../rendering.md#what-the-deleted-render-features-plan-left-behind-2026-12-24)
effect per lighting path; a human pairwise comparison recorded in
[the samples notes](../samples.md) with its goldens; a material edited once
correct on both paths; the web demo showing the complete raster picture; and a
recorded frame budget for both paths and the browser (none is recorded, for the
raster path either).

**Sundial's and alcove's rungs** each need the rung selectable beside the raster
ones (`r_shadow_filter` and `r_shadow_split`; `r_ssao_technique` and
`r_ssao_split`), a device clamp named on the panel and in the summary, a golden,
its cost in `ShadowCost` or `OcclusionCost`, and for alcove the traced term as
the reference the screen-space gathers are judged against.

`crcbl-vk` grants `ACCELERATION_STRUCTURE` without requiring
`BUFFER_DEVICE_ADDRESS`; a build verb needs device addresses, so the pairing is
decided with it.
