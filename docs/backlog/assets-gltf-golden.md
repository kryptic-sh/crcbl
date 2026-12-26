# No golden or frame time over a real glTF scene

2026-08-27

`gltf_e2e` draws synthetic quads; only Suzanne is committed (the rest of the
shelf is fetched in CI and only checked to import). A model that still imports
but looks worse, a dropped normal map or a coarser LOD, passes. The
[assets and scenes](../tooling.md#what-the-deleted-assets-scenes-plan-left-behind-2026-09-25)
plan's exit, a Sponza-class scene loaded through `.scn/`, server, replication,
client and GPU pools at the
[GPU-driven rendering](../rendering.md#what-the-deleted-gpu-driven-rendering-plan-left-behind-2026-09-24)
frame targets with a sandbox fly-through, is unmet: `crcbl::scene_mesh` now lets
a chunk name a glTF, but no scene of that size has run the path or has a
recorded frame time on any tier.
