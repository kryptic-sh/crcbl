# A scaled instance gets no cone cull, and its LOD coverage is thin

2026-08-23

- **A non-similarity instance is culled by its bounding sphere alone:**
  `cluster_survives` and `cluster_cull_verdict` skip the cone test unless the
  transform preserves angles. The bound that would widen the cone, and what it
  cost to check, are in [the rendering notes](../notes/rendering.md) (_A cone
  under a linear map_). Left: an exact κ in the shader (or `draw_gen`), inflated
  by a stated margin, the axis taken through the cofactor, and the `scale` skip
  in `gltf_render` no longer warning about lost culling.
- **No GPU test drives a non-similarity instance whose cluster normals turn
  oblique under the scale**, where the old cone rule was wrong. `vk_e2e`'s
  `a_scaled_instance_keeps_the_clusters_its_own_size_puts_on_screen` scales one
  and covers the sphere half.
- `select_level` judges a scaled instance at its drawn size, but: only text
  equality holds the radius half (the dunes DAG never crosses a threshold on
  it); every level-selection test scales uniformly, so a shear's over-estimate
  is untested; the device oracle leans on an `f32` identity; and no browser
  draws a scaled DAG.
