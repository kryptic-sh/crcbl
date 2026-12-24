# Material pages and the v2 vertex layout: what no test reaches

2026-09-06

- **No end-to-end import of a packed or normal page:** `gltf_e2e.rs` has an
  emissive texture only, no `metallicRoughnessTexture`, `occlusionTexture` or
  `normalTexture`. The meshes themselves draw on vk, WARP and Metal.
- **Two page extents in one document** are checked on the host and the null
  backend (`a_document_sizes_each_page_from_its_own_images`), on no device.
- **Environment specular is not occluded** by the occlusion map; it is a rung of
  its own.
- **`uv1` is never written**, and a `TEXCOORD_1` is reported as skipped.
- **`UvRange::MAX_RELATIVE_ERROR` is not tested for an offset that dwarfs the
  extent** (coordinates near 10000 spanning a hundredth of a unit), where `f32`
  spacing dominates. Not believed to matter for real UVs.
- `QTangent([0; 4])` decodes to NaN. Declined to guard it until a mesh is read
  off disk; the cooked mesh is [unbuilt](assets-bake-and-cooked-mesh.md).
- **Every page kind is one image**, so its layers share an extent, format and
  mip count. Decided 2026-09-06: several pages bucketed by size class, one
  binding a bucket, `base_color_texture` split into bucket and layer (bindless
  stays a seam capability with no renderer path). Measure first how many classes
  the shelf glTFs and the fixtures produce, and check the count against
  `maxSampledTexturesPerShaderStage` ([options](../notes/backends.md)).
- **A material is a start-up write:** `MaterialTable` has one host-visible
  buffer and no ring. The first animated material makes it a ring (and
  `instance_pool`'s dirty ranges worth sharing).
