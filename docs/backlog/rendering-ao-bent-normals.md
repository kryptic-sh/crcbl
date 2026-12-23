# Bent normals: the channel change and GTSO are decided and unbuilt

2026-09-06

Both decided on 2026-09-06; the `ssao_bent_normals` tier key half is built.

- **Specular occlusion:** the channel becomes an octahedral direction (`.gb`)
  plus a cone angle (`.a`), and GTSO (Jimenez et al. 2016) is added. It retires
  the reflections plan's refusal of specular occlusion.
- **Slerp the bent direction back** to the shading normal by (1 − occlusion) in
  `mesh.slang`'s `bent_normal_at`, then re-measure the `Probes` cross-path LSB
  level (expected: one). Today a normal map's perturbation is lost to the sky
  and probe terms wherever a bent direction exists. The world-space direction
  stays; view space was declined.
- The widened target's bandwidth cost is arithmetic only: both arms of
  `r_ssao_bent_normals` write `Rgba8Unorm`, so pricing it needs a one-channel
  chain.
