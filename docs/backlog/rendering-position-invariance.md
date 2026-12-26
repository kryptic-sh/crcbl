# Positions shared by two shader stages are not held invariant

2026-09-11

Two entry points that compute one surface's position must agree to the bit, or
depth tests and cross-path frames drift. Nothing holds that on every backend.
Whether any driver differs today is not confirmed.

- **Vertex stage against mesh stage** (the two geometry paths). `vertexMain` in
  `mesh.slang` and the mesh stage in `mesh_cluster.slang` mark their shared
  outputs `precise`. Commit `e264f3d2` added it for D3D12, where DXC evaluates
  it as written and hardware had differed by one level; it records that WGSL and
  MSL take none. `msl/mesh.metal`, `msl/mesh_cluster.metal` and `wgsl/mesh.wgsl`
  hold no `precise`, `[[invariant]]` or `@invariant`. Vulkan is unheld too:
  `spirv-dis` on `spirv/mesh.spv` and `spirv/mesh_cluster*.spv`, searched for
  `NoContraction`, finds none. WGSL has no mesh stage.
- **Depth pass against forward pass** (the vertex path, without a mask).
  `depthVertexMain` has no `precise` and relies on doing the same multiplies in
  the same order as `vertexMain`, as its doc comment says. On D3D12 only one of
  the pair is `precise`, so DXC may compile them differently; Vulkan, Metal and
  WGSL hold neither. A difference would move occlusion and shadows.

What it would take: a check per backend comparing the depth the two passes
write, and the two geometry paths' output, then `precise` or `invariant` on both
entry points of a pair wherever Slang can emit it. Whether Slang can emit WGSL
`@invariant` or MSL `[[invariant]]` is unchecked.
