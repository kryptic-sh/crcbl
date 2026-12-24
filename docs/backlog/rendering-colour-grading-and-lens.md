# Colour grading, depth of field and lens artefacts are unbuilt

2026-09-24

**The grade, decided 2026-09-06:** a post-tonemap 3D lookup table.

- 32³ `Rgba8Unorm` (not an sRGB view: the texels are the output), sampled
  trilinearly, authored as Adobe `.cube` and parsed at load.
- A path on `CameraStack`, resolved against the stack file's directory: the
  first pass parameter with a serialized form, so it sets the shape.
- Absent means a flag in the tonemap block and no sample, never a ramp or a 1³
  table, so no golden moves.
- Inside the tonemap pass, after the curve and before the AA resolve; with
  [pass fusion](rendering-pass-fusion-and-exposure.md), before the luma write.
- The engine's first 3D image (`ImageType::D3` is on the seam); it is uploaded,
  so it does not wait on a 3D transient pool.
- Tests: a stack with no grade draws the same bytes; a graded frame matches a
  host trilinear lookup. A transparent view's alpha is untouched.

**Depth of field, chromatic aberration, vignette and grain** follow it: each
needs the same per-pass parameter shape. No design.

**The other camera-stack passes carry no parameters** (every pass type in
`stack.rs` but `AntialiasingPass` is field-less): the shadow atlas budget and
cadence, bloom's strength (no setter), the froxel sample count (no setter),
`ExposureAdaptation`, and nothing yet for AO, reflections or contact shadows. A
serialized form is a decision per type.

**Bloom.** Its Karis average is gated by the golden alone: `Scene::Bloom`'s
emitter is smooth, so a fixture with a one-pixel firefly is what would test the
claim. No sample golden has bloom in it (lantern takes it only through
`--stack`), and it stays outside `RenderEffects::DEFAULT_STACK` for the reason
on the constant.
