# Frame pacing when idle or in the background

2026-09-17

[Parked](perf-review-parked.md).

- A minimized window is not tracked, so `Loop` renders at the frame cap on every
  shell without `ShellCaps::FRAME_CALLBACK` (only Wayland has it, and holds a
  frame until the compositor asks), and the editor redraws while nothing
  changes. Measure CPU time, wakeups, present rate and input latency focused,
  unfocused and minimized before adding an idle mode.
- `spin_until` may spin up to half of each period (`SLACK_PERIOD_SHARE`): cap
  the spin absolutely and skip it under FIFO.
- `FramePacer`'s `SPIN_GUARD` has never been swept (not checked since
  2026-08-30).
