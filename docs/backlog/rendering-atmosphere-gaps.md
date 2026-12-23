# Atmosphere: the sun disc, the sweep and what no test reads

2026-09-05

Aerial perspective under reflections and water is in
[reflections](rendering-reflections-gaps.md).

- A mirror shows the sky without the sun: `sky_environment` reads the sky-view
  LUT, and only `sky.slang` adds the disc (Hillaire and Unreal do the same).
  Whether it is wanted is the question: a body that bright reflected may fizz.
- No cubemap sky, for a scene whose environment is an authored image rather than
  a planet. Its own rung, not blocked by the atmosphere; no design.
- A disc smaller than a pixel is not prefiltered, so it pops as it moves. The
  energy-correct form is `θ = max(θ_sun, pixel)` with the radiance divided to
  match, which needs the pixel's angle in `SkyParams` and ties a golden to the
  extent. A `smoothstep` edge was declined: it adds energy.
- The striped march under a moving sun has never been watched (`apps/sundial`):
  whether `SKY_VIEW_BUILD_ROWS`' lag is acceptable is unknown.
- One sample a slice in world units: at 0.2 km a unit the read is 25% off inside
  the first slice and along the zenith. Sub-steps or a far end in kilometres.
- Extinction is the scalar mean transmittance, so a far surface under a low sun
  is not reddened.
- Unheld: the ramp between a mirror and the cutoff (only its ends), the ambient
  row's `x` lane on a device (the `-X` wall under `ATMOSPHERE_SUNS[1]`), and the
  ground arm of `sky_prefiltered` per texel.
- The aerial composite's device cost is unpriced (`apps/lantern` with a
  temporary `set_atmosphere`), and the browser's slowdown table predates it.
