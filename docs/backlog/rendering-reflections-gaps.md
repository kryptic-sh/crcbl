# Reflections: air, fog, the off switch and checks that are missing

2026-09-24

- **A reflection arrives unfogged.** `mesh.slang`'s height fog and the froxel
  composite both run before `ssr_blur.slang` adds the reflection, and aerial
  perspective is composed under the same pass; water, drawn after it, is not
  under the air either. Fix: fog the reflection by its ray's transmittance in
  the blur, or move the composite after the resolve. Blocked on a fixture: no
  golden has both a medium and reflections, so the change could not fail a test.
- **With `REFLECTIONS` off a metal has no ambient specular.** Not decided
  whether the off state gets the prefiltered sky alone; a copy in `mesh.slang`
  would count the sky twice with the pass on.
- **The probe environment is computed before the march for every pixel.** The
  2026-09-06 decision restricted it to pixels whose ray missed; moving it after
  the march was tried on 2026-09-30 and saved nothing
  ([rendering notes](../notes/rendering.md), _SSR's cost_). Not measured since
  on lavapipe, where the pass costs most.
- **Reduced march (`ssr_resolution`):** the shipped form is untimed, no golden
  is taken below a share of 1, and no browser has drawn it.
- **Nothing is known to catch a raw roughness store:** it passed `depth_probe`
  on radv and lavapipe, which round the tie up as `mesh.slang` does. Only the
  CPU mirror and the reloaded-level assert hold the rounding, and they red on a
  device that rounds down.
- **The renderer's `NO_REFLECTION` clear has no pixel observer:** clearing the
  reflectivity attachment to zero passed `run-render-e2e.sh`. A counter of
  marches started would see it.
- **`ssr_blur.slang`'s roughness weight is unmeasured:** no fixture puts a
  mirror beside a rough surface at one depth. A mirror strip in lantern's brass
  block, or its panel on the floor, would give it one.
