# Intermittent CI failures not yet explained

2026-10-16

Re-run only the failed job; treat a second failure on the same commit as real.

- **Hyprland e2e**, `caps_lock_changes_the_keysym_and_not_the_shortcut_keysym`:
  timed out waiting for the A with Caps Lock on (run 49163054124). Whether the
  press is late or lost is unknown.
- **Sway e2e F11**: "F11 did not leave the sandbox borderless" (runs
  45794429002, 45906490550; `x11 e2e` failed beside the first with a reconfigure
  timeout). The sandbox went borderless but its exit summary said 1280x720.
  Suspect, unverified: the configure-ordering race that `run-wayland-e2e.sh`'s
  `wait_for_frame_at` describes.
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
- **`a_shadowed_point_lights_faces_are_the_six_the_host_built`** (Metal): "the
  mesh pool's uploads did not complete within 10s" on a slow runner (run
  41438372516).
- **The editor's `random_histories_walk_back_through_every_state`** can pass
  nextest's limit on a loaded machine; a fresh proptest seed and the disk set
  its time (20 to 190 s).
- **A primitive shaded black on Windows lavapipe**
  (`depth_probe::reversed_z_puts_the_nearer_surface_in_front_and_standard_z_would_not`):
  five failures from 2026-08-12 to 08-14 (`e8d3dab` to `bfc270c`). The near quad
  won the depth test and shaded to the clear colour. The test runs on that job
  again since 2026-08-20 and passed on 2026-12-23; `GALLIVM_PERF: nopt` since
  2026-09-22 changes what a quiet spell means. A recurrence wants the depth
  attachment read back (needs `TRANSFER_SRC` on `scene_depth`).
- **The vk render goldens faulted with `0xc0000005`** in 7 and then 19 tests at
  the default thread count on an RX 7900 XTX (2026-09-24), with validation
  errors about a command pool still in use; each passed alone and the suite at
  `--test-threads 2`. Unattributed; command-pool reuse changed since
  (`32d7140a`) and it was not re-run (not checked since 2026-09-24).
- **Pages:** the finger-typed console on breakout (runs 36071089453,
  37409100181), tumble's heartbeat falling short of the check tick (runs
  36075292483, 37614793414, 38443118752, 38795753186; 37614793414's artifact
  reached tick 600 with the pinned hash, so a missed deadline, and a green run
  of 2026-12-23 spent 166 s of `POLL_WALL_CAP_MS` on that check), and the
  Windows probe page never becoming ready (run 38479086250).
- **shard's gameplay waits** timed out once in the browser (PR #18, 2026-09-11)
  and passed on the retry. The job has been split into check groups since;
  unexplained.
- **A grass frame hung Metal's paravirtual device** (run 36652393660,
  `kIOGPUCommandBufferCallbackErrorHang`), which no deadline changes. If it
  recurs, split the frame's submission; a smaller field means re-measuring the
  strand and fin claims.
- **`a_session_changing_more_than_a_datagram_holds_updates_back_and_converges`**
  (`crcbl-server`'s `host::udp_tests`) passed `WAIT_LIMIT` once in a local run
  beside three compiling worktrees (2026-10-06). Real loopback against wall
  time: only a failure on an idle machine or in CI counts.
- **Breach's locked Escape** held the pause and not the unlock once in six local
  runs (2026-09-06). The gate now prints a `pointerlockchange` and `keydown` log
  on failure; a recurrence is the evidence this lacks.
- **A lavapipe segfault** in
  `two_submissions_referencing_one_destroyed_buffer_keep_it_alive`, seen once in
  CI and never locally. If it recurs, compare the Mesa versions first.
