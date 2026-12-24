# Horde and asteroids: gameplay gaps left in the samples

2026-09-23

Horde's scale figures and its exit criteria are in
[the samples notes](../notes/samples.md). Nothing below that rests on a
measurement or on a person looking or listening was checked since 2026-09-23.

Horde:

- **"Playable and mildly fun for 5 minutes" cannot hold at the plan's count:**
  `--prefill 5000` and above kills the player in under a second. A bigger arena
  (the walls are what make kiting finite) or a count that is only a benchmark
  target; nobody has decided. The criterion also never said which crowd, spread
  or converged.
- **A full field drops loot silently** (`MAX_PICKUPS`); a potion can be refused
  by a field of gems. Nothing shows `pickups_dropped`. Dropping the oldest gem
  instead would fix both.
- A potion lands one pickup away from the brute's gem, so both are taken at once
  and it is never a choice.
- `POTION_DROP_CHANCE` was tuned against the autopilot; nobody has played it.
  Gem and potion differ by silhouette only, unchecked on a real display or
  against a colour deficiency.
- The level-up screen has no skip, and only `RapidFire` has a cap.
- The HUD line is bounded by a test at the shipped enemy cap only; at
  `--max-enemies 10000` after a long run it would outgrow its backdrop (argued,
  not seen). A HUD that sizes its own panel needs a `crcbl-ui` widget.
- Enemies pile along walls, and nothing makes the arena a plane:
  `clamp_to_arena` passes `z` through, so a body given a non-zero one is never
  brought back (no production path makes one).
- The wizard's walk cycle has never been watched.
- How many props one view holds is not pinned; only the count over the arena is.
- No golden has the pause menu over a playing field; a second capture of the
  prefilled golden with the menu up would be the first.
- The title-screen focus test (`a_focusing_click_…_title_screen_up`) is horde's
  alone; another start screen with a destructive first item needs it.

Asteroids:

- The ship does not see a rock across the wrap seam until one of them wraps.
- The level-three burst fixture can be played
  (`crates/crcbl-audio/tests/burst-reference.wav`), and nobody has listened to
  it.
