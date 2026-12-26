# Planar and cone-traced reflections are unbuilt

2026-09-24

The Hi-Z march is built. Rung 4, ray-traced reflections, waits on P7C.

**An L1 probe in a mirror is a gradient, not a room.** The fix is prefiltered
radiance cubemaps, which need the filtered read `ssr.slang` refuses. Trigger:
somebody looking at lantern's panel and objecting.

**Planar reflections (rung 2):** a second scene draw through the camera mirrored
in the plane, sampled by the surface; one plane a frame, flat mirrors and flat
water only. It needs:

- A reflected, oblique-clipped projection (Lengyel's near-plane clip re-derived
  for infinite reversed-Z, winding flipped). `Projection` has only `Perspective`
  and `Orthographic`; the oblique matrix is portable where `clip-distances` is
  not.
- `ForwardRenderer::create_view` for the camera, and a material that reads the
  view at its own screen position.
- Tests: a golden per rung, an object a scripted move takes off screen, and
  nothing behind the plane in the reflection.

Waiting: the [mirrors](../plan/sample/mirrors.md) sample plan (milestone 1),
[the water plan](../plan/water.md) and tide's milestone 6.

**Cone tracing over a colour pyramid (rung 3):** contained to `ssr_blur.slang`,
which approximates roughness with a weighted blur. Two costs:

- A pyramid of the pre-reflection scene colour. Bloom's chain cannot be borrowed
  as it is: it is separate single-mip images, recorded after the SSR composite,
  and off by default. SSR builds its own, or bloom moves ahead of the march,
  which changes what bloom blurs.
- A `SampleLevel` at a computed LOD, a filtered read four rasterisers choose
  differently. The goldens must absorb it through structural ratios, never a
  per-driver re-bless.
