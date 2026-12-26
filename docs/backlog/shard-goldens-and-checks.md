# Shard: what its goldens and browser checks do not reach

2026-08-26

Milestone 1 is built; the [shard](../plan/sample/shard.md) sample plan carries
what is not.

- **Goldens withhold `SAMPLER_ANISOTROPY`** (`tests/golden.rs`'s `BASE`): radv
  and llvmpipe filter the tiled floor differently past the tolerance, so the
  path the sample ships is in no reference. It would take a golden per driver or
  a mip-bias control on the page sampler.
- **Goldens cover the geometry axis only:** none draws `ArrayPages`, the
  browser's binding model (withhold `DESCRIPTOR_INDEXING`).
- **No flag holds a render path down** (sample rule 12): `gpu.rs` passes
  `ForcedPaths::default()`; `apps/quarry`'s `Forced` is the shape.
- **Not driven in a browser:** the pause menu's rows and the F3 panel (the pause
  itself is), `Q`/`E`, a touch walk or swing (no `touch` row in `EXPECTATIONS`),
  and the adept and warden. The `geometry` and `binding` selectors were not
  shown red.
- **Nothing asserts** the return to spawn when the character is downed, or that
  foes and the character stop each other.
- **Saves:** no test drives the loop's autosave from a windowed run, since a
  headless one has no vault (`app::save_tests` hands it a scratch one); a
  `--save-dir` flag, which
  [persistence](../simulation.md#what-the-deleted-persistence-plan-left-behind-2026-09-24)
  asks for on servers, would close that. Nothing asserts the save on close from
  a page (the gate's reload fires it, and an autosave satisfies the same check),
  and it was never run from a real window. The store itself is in
  [web persistence](web-persistence-gaps.md).
