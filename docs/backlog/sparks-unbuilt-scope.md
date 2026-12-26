# Sparks: the workbench, the stock effects and per-effect goldens

2026-08-27

Milestone 1 of 5 is built; the [sparks](../plan/sample/sparks.md) sample plan
says what the gallery shows. The engine's half is
[particles](particles-gpu-system.md).

- **The workbench page** (parameter inspector, curve and gradient widgets, spawn
  on click, freeze and step), the editor's inspector and the retrofit into
  towers, horde and orbit. `crcbl-ui` has no curve editor or gradient bar.
- **Seven of the nine stock effects** (fire, muzzle flash, rain, snow, swirl,
  explosion, rocket trail), several of which need render modes that do not
  exist.
- **No `crcbl vfx render` or `lint`**, so no golden frame per effect; pixels
  were never checked on Metal or D3D12.
- **Colour is quantised** to `effects::PALETTE_STEPS` material rows, and alpha
  is ignored by the opaque forward pass (effects fade by shrinking).
- **Not measured:** the exit criterion's 1k effect instances at 60 fps, and that
  a block of `set_instance` calls coalesces into one upload.
