# Probe volume: the traced updater and relocation are unbuilt

2026-09-24

**Traced updater:** a second producer writes the same irradiance rows and depth
maps from inline ray queries, every frame, on vk, dx12 and Metal (WebGPU stays
raster). One ray gives radiance, distance and backface, and dynamic objects
occlude. A fixed direction set, single bounce, no accumulation
([the history decision](rendering-temporal-goldens.md) governs a second one).

- Waits on the acceleration-structure seam
  ([ray tracing](rendering-ray-tracing.md)). `Features::RAY_QUERY` exists and
  nothing reads it; Slang cannot emit ray queries for Metal yet and dx12 is
  deferred, so Vulkan is first.
- A selector on the volume beside `ProbeUpdate`, a price before it counts, and
  tests: the two leak tests and `Scene::Probes` on this producer, plus a wall
  moved after load that hides a probe.
- The reader contract must not change: a producer that needs a shader reader
  change has broken the design.

**Relocation:** DDGI's rule, a probe whose samples are mostly backfaces is moved
or disabled. The raster capture has no backface channel, so it lands with
whichever producer reports one first. A move is a recapture of the row, the rule
reads captured geometry only, and a disabled probe weighs zero in every reader.
