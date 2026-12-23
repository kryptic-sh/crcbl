# Volumetric fog: gaps, and froxel rungs 3 and 4

2026-09-24

- A light whose radius is shorter than its far slice is missed when the midpoint
  is outside it. The fix is several fixed sample points along the slice (rung
  3); jitter needs a history.
- No demo you can run draws a medium. `apps/lantern` asks for the effect and
  hands over no `Fog`: air there needs four golden claims restated against a
  vacuum arm and both goldens re-blessed, or a demo whose charter is the medium.
- The composite's partial slice nearest the eye, and a lamp's glow in it, are
  guarded by a text read only. A frame test needs the depth attachment on the
  host (no accessor) or a slab at one known view depth inside the first slice.

**Rung 3** (unscheduled): a filtered 3D target, a scattering grid of about an
eighth of the frame, and a sample count per tier.

- `TransientImageDesc` has no depth field and the pool is 2D only: the engine's
  first transient 3D image, so a real draw on each of four backends, first.
- A depth-aware upsample: generalise `ssao_upsample.slang` or write one.
- No temporal reprojection and no per-frame jitter.
- Tests: the froxel suite unchanged at the midpoint count, a pan that changes
  continuously, a far small lamp. It should shrink `FROXEL_TRACKS`.

**Rung 4:** a density field instead of the height profile. Who authors it
(volumes, noise, a simulation) is unanswered.
[The water plan](../plan/55-water.md) wants it for underwater shafts.
