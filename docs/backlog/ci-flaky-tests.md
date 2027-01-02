# Intermittent CI failures not yet explained

2026-10-16

Re-run only the failed job; treat a second failure on the same commit as real.

- **The options demo's save check** (group C of `web/tools/browser-e2e.mjs`,
  "the settings file is on the browser's own file system") failed on Pages run
  52070557361 (SwiftShader, 39 ms a frame). The first beat after the edit read
  72%, three of its four nudges, where passing runs read 64%. After SAVE the
  screen stayed at 64%, `edits: 2`, "unsaved edits", and the reloaded page
  opened on 72%. Suspect, unproven: SAVE ran before the last nudge arrived. The
  script waits for any gain below unity, not for all of its nudges.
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
- **Two `mesh_e2e` price tests on Metal:**
  `grass::the_price_of_the_blade_passes` compares p50 (median) pass timings of
  near and far levels on a fixed camera;
  `occlusion_price::the_price_of_occlusion_culling_behind_walls` compares
  average instances per reported frame between culling and plain renderers over
  `OCCLUDERS_PATH_FRAMES`, which wraps, so its 48 recorded frames repeat path
  positions (M3 Pro, 2026-12-26). Occlusion failed once on `f7628a86`: "the
  culling renderer drew 132.1 instances a frame and the plain one 129.4 over the
  same path, hiding 297". Alone it passed 12 of 12 on `4d20549c` and `f7628a86`,
  each time with 58.7 against 151.3 over 48 reported frames; full suites
  reported only 4 to 8 frames, with averages from 33 to 185 (culled) and 91 to
  265 (plain) across `6f162f89`, `4d20549c` and `f7628a86`, and it passed in 5
  more full suites on each of the last two. Grass failed 1 of 5 full suites on
  each of `4d20549c` and `f7628a86`; the message on `f7628a86`: "3.692417 ms
  with every blade near and 19.555125 ms with every blade far". Both helpers
  submit the loop's frames back to back and call
  `PassStats::record(timers.latest())` each iteration; `PassStats::record`
  ignores an empty report and a frame id already recorded, and the helpers do
  not read or record the timer ring again after `device.wait_idle()`.
  **Occlusion:** `occlusion_price` also averages `renderer.cull_stats()` over
  distinct reported frames, so the culling and plain rows can report different
  frames of the wrapped path. **HYPOTHESIS, not proven:** the suite's parallel
  load is why few occlusion frames report. **What a fix would take:** in
  `occlusion_price`, make the measured population identical — drain and record
  every remaining resolved timer report after `wait_idle` (or wait for each
  frame's report before moving on), and tie each cull-stats sample to the path
  index that produced it so both rows average the same indices, or assert over
  matched per-frame pairs. The cause of the occlusion failure is open; the same
  parallel GPU load as grass is perhaps it. The test passed in every serialized
  full mesh suite; it was not rerun alone at pull request #106's `7582beec8`.
  **Grass:** the early timestamp read was suspected and is ruled out as the only
  cause: on the M3 Pro at pull request #106's `195f57f8d`, with the query wait
  from that pull request in place, grass failed 3 of 10 full mesh suites
  (against 1 of 5 on each of N7 and N8; too few runs to compare rates). The
  failing near/far p50 pairs were 3.908333 and 14.938667, 7.895625 and 8.068416,
  and 3.513958 and 5.467791 ms. The cause is open. **HYPOTHESIS, not proven:**
  other GPU tests in the suite run at the same time (`.config/nextest.toml` lets
  8 through), and their work lands inside the timed passes. At pull request
  #106's `7582beec8`, grass passed 20 of 20 runs alone and all five full mesh
  suites run one test at a time passed (near p50 3.12–3.22 ms against far
  1.05–1.07 ms); in ten full mesh suites, run one after another with their tests
  in parallel, at pull request #106's `195f57f8d`, it failed 3 and swung near
  3.3–16.2 ms and far 1.1–14.9 ms, with all 48 frames reported in every row.
  Medians swung about 5 to 13 times between runs, passing runs included, and
  which tests overlapped did not separate pass from fail. Metal pass timings
  from an offscreen loop cannot be trusted while other GPU work runs at the same
  time; measurements are in [the Metal baseline](../metal-local-baseline.md).
  Since #110 `.config/nextest.toml` runs these two and the other price tests
  alone; whether that ends the failures is still to be seen.
- **Three price tests still run beside others:**
  `shadow_tiles::a_demoted_rig_costs_no_more_in_the_shadow_pass_than_a_whole_cell_one`,
  `shadow_tiles::a_budgeted_frame_costs_less_in_the_shadow_pass_than_an_unbudgeted_one`
  and `shadow_cache::a_moving_camera_prices_the_shadow_pass` are not in the
  price filter of `.config/nextest.toml`. They panic when fewer than 20 frames
  are recorded, the reason #116 gives for keeping other tests in it. None has
  failed that way as far as we know. Add them, or say in the filter's comment
  why not. The comment on `shadow_pass_prices` in `shadow_tiles.rs` says that
  its two tests are not in "the price filter": adding them makes it untrue, and
  until then it should name the file.
