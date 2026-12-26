# Ragdoll runtime: what `crcbl-ragdoll` left

2026-10-14

For EW's corpses, the owner's highest EW priority. The
[ragdolls](../plan/ragdolls.md) plan is the design; joint limits have
[their own item](ragdoll-joint-limit-leftovers.md).

- **No ragdoll-specific GPU golden** of GPU-skinned limbs against the bodies:
  the palette is checked on the CPU every tick, and `mesh_e2e/skinned_motion.rs`
  checks the GPU draws what it is given.
- **A networked client's tether targets are a tick old.** Extrapolating each by
  the server's joint velocity would need the snapshot to carry it. Not asked; EW
  has no networked detail clients yet. Above about 45 Hz a stiffer tether does
  worse even with current targets, cause unchecked.
- **No hitbox handoff** (delivery step 2 of the [ragdolls](../plan/ragdolls.md)
  plan): nothing turns the server's ragdoll into hitboxes.
- **The awake cap settles the longest-awake ragdolls**, not the canned pose the
  [ragdolls](../plan/ragdolls.md) plan describes for excess deaths; no canned
  pose exists.
- **`Ragdoll::rise_point`'s reach ray** is one line at hip height: it misses a
  low rail below or a gap it threads, and takes the first point that stands, not
  the nearest.
- **The debug view** draws no contacts, and no frame of it has been looked at.
- **Untested:** the spawn path removing bodies when a joint is refused, a
  non-uniform skeleton scale, spawn at a different scale.
- **Tethered ends:** over 32 perturbed blows the tethered peak was 0.144–0.178 m
  against a 0.172 m chest, and 8 runs ended 1.7–4.1 cm apart where the rest
  ended within 2.1 mm (2026-11-01). Whether those tethers slept before
  converging was not looked into.
