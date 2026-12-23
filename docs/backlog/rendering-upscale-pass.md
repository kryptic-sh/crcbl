# The engine's own upscale pass is incomplete

2026-09-21

**Decided by the owner (2026-09-21):** scaling from render to output resolution
is the engine's job, in its own pass on every backend; the compositor path is
not built towards. Today `crcbl_render::upscale` is one Catmull-Rom spatial
filter, `render_scale` clamped to at most 1. Owed:

1. A selectable filter setting: nearest or integer, bilinear, Catmull-Rom, and
   an edge-adaptive one in FSR 1's class, tested against the reference's output.
2. Sharpening as its own knob, usable at full scale.
3. Dynamic resolution from GPU frame time.
4. Temporal upscaling, which shares jitter and history with TAA (the gap survey
   refused a history buffer for now).
5. Optionally, scale above 1.

Each filter is one Slang source for `spirv, wgsl, msl, dxil` through the render
graph, verified on vk and in the Metal, WARP and browser gates. CI already runs
`mesh_e2e::render_scale` on lavapipe, D3D12 and Metal (`run-mesh-e2e.sh`); no
browser gate scales. A vendor SDK could only be an optional extra.
