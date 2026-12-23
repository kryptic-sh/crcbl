# CI speed: two calls that trade coverage or process

2026-10-31

Pages sets the push cycle; see [CI speed](ci-speed.md). Each of these changes
what is checked or how work is pushed:

- **Group I's 20-frame windows** cost 8–10 minutes on breach and shard. Options:
  keep them; or per-kind limits read from `liveObjects()` (the fix the gate's
  own comment names), which changes how strict the leak check is. Recommendation
  (not an answer): keep, because the per-kind limits are not designed and the
  current check counts every object.
- **Not waiting for Pages before the next push** would roughly halve the cycle;
  `pages.yml` already cancels a superseded `main` run. Options: keep waiting; or
  push on a green CI alone. Recommendation (not an answer): push on CI alone and
  read Pages on the newest push, because the cancellation means only that run
  finishes anyway.
