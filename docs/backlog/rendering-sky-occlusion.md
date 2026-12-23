# The sky light has no occlusion

2026-10-29

Reported by EW, who wants to be told when it lands. An indoor surface is lit by,
and reflects, open sky in both the specular and the diffuse term, so no material
setting is a clean stopgap. It needs a sky-visibility term for both, from the
probes' visibility maps or an AO-style bent cone. EW also saw a held gun lit
lighter and bluer than the same steel on a table with reflections off; probably
probes and sky sampled at the held position, not verified.

**Decided 2026-09-06, not built, for the probes' half:** `probe_gather.slang`
reads no sky, so an `EveryFrame` volume still lets `sky_irradiance` through
every wall the probes respect. For each octahedral texel of a probe's depth map
whose depth is far, the gather adds the sky radiance in that direction, and the
host zeroes `frame.sky_sh_*` for that volume. Tests: a leak fixture with a wall
between a probe and open sky; lantern and shard are re-blessed. It was scheduled
after [the scroll ring](rendering-probe-scroll-and-capture.md).
