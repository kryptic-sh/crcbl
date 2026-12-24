# Should the published demos show the debug overlay?

2026-09-06

The overlay defaults to `cfg!(debug_assertions)` (`Common::debug_overlay`,
`crates/crcbl/src/args.rs`), which is sample rule 4's "on by default in dev
builds". The demos on `crcbl.kryptic.sh` are release builds, so a visitor has to
press F3. Every demo page's controls list names the key, and so does the hint
line of every demo but asteroids, breakout, flappy and horde. Turning the
overlay on there is a change in each app.

- **Keep it hidden:** the page shows the game; frame times are one key away.
- **Show it on the published demos:** the engine's figures are the point of a
  demo site; it covers part of every picture and every phone screen.

Recommendation: keep it hidden and add F3 to the four hint lines (a
recommendation, not an answer).
