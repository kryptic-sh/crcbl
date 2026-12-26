# Quality settings: unread keys and tier rows without a knob

2026-10-26

The tier table and the key names are in [the backend notes](../backends.md);
`presets.rs` covers the keys that have readers.

- **Named in the catalogue with no reader:** `shadow_quality`,
  `shadow_distance`, `texture_quality` (first form: a `lod_min` clamp),
  `draw_distance`, `lod_bias`, `particle_quality`, `decal_density`,
  `motion_blur`, `film_grain`, `chromatic_aberration`, `depth_of_field`. A rung
  does not fit `VIDEO_KEYS`, which maps a key to one `RenderEffects` bit.
- **Display keys with no reader:** `monitor`, `resolution`, `brightness`,
  `hdr_output`, `fov_degrees` (`NAMED_VIDEO_KEYS`). `resolution` also lacks a
  live seam: no `Shell` call resizes a window after `create_window`; with a
  `set_size` on every backend the confirm flow would take it.
- **Tier rows with no key:** the shadow atlas and light budget, the probe
  volume's levels, Hi-Z and cone-traced SSR, the froxel sample count and the
  ray-traced rungs. Each needs a key with a reader, then the column, then a
  measurement per tier; anisotropy's column was set unmeasured.
- The engine's own settings screen (P10) is unstarted; carry over
  `apps/options`' next-start and held marks.
- No test draws a frame with a whole tier selected or meets the device clamp
  through one. Nobody has looked at the `QUALITY` caption in its column.
- `with_platform_storage`'s native and wasm arms have no test.
