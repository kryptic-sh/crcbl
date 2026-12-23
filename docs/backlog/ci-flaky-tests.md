# Intermittent CI failures not yet explained

2026-10-16

Re-run only the failed job; treat a second failure on the same commit as real.

- **Hyprland e2e**, `caps_lock_changes_the_keysym_and_not_the_shortcut_keysym`:
  timed out waiting for the A with Caps Lock on (run 49163054124). Whether the
  press is late or lost is unknown.
- **Sway e2e F11**: "F11 did not leave the sandbox borderless" (runs
  45794429002, 45906490550; `x11 e2e` failed beside the first with a reconfigure
  timeout). The sandbox went borderless but its exit summary said 1280x720.
  Suspect, unverified: the configure-ordering race of "Sway loses a
  `resize set`" (in `docs/backlog.md`).
- **A horde test hung on Windows**
  (`two_games_with_one_seed_agree_about_every_run`, run 42787524043; 300 local
  runs passed). Suspect: a lost wake-up in `Pool::par_for` on a starved runner.
  A second occurrence, a stress test with more threads than cores, or a watchdog
  that dumps every thread would settle it.
- **`a_reserving_bar_is_told_when_a_full_screen_window_opens_and_closes`**
  failed with no `FullScreenApp`; the test now delivers the notification itself
  in Windows' quiet period. A failure with any other shell state would say that
  guess is wrong.
- **Flappy's sRGB check** (group G of `web/tools/browser-e2e.mjs`): on Pages run
  41173240354 (SwiftShader, 43 ms a frame) the HUD showed `Playing` and the sky
  sample still read the death screen's dim, so the bird died during the window.
  Local SwiftShader cannot read canvas pixels here, so it reproduces only on CI.
  Options: sample as soon as the started line appears; keep flapping between
  samples; make the started state immune to dying for the read.
