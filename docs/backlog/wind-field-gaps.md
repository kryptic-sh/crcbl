# Wind: only grass reads the field

2026-09-16

W1 of [the wind plan](../plan/56-wind.md) is built (`crcbl-wind`); W2 to W6 are
its slices.

- **On the CPU `crcbl_phys::WindQuery` has one implementation and no caller.**
  W4's rigid-body drag needs per-body medium properties, which do not exist, so
  `crcbl-server` does not link `crcbl-wind`, against decision 6; the edge lands
  with the first simulation consumer.
- The intensity layer is one repeating image, not paged per world tile as
  decision 1 asks; blue and alpha of both layers are unread, and there is no
  vertical component.
- The GPU copy of the layers lives in `crcbl_render::grass`, its only consumer;
  a second one (trees at T1, water) moves it to a holder of its own.
- `DEFAULT_GUST_WAVELENGTH` is a starting value, not a measurement, and changes
  nothing until a caller raises `Weather::gust_amplitude`.
