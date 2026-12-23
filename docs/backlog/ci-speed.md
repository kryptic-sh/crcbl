# Speed up CI: Pages sets the push cycle

2026-10-20

Asked by the owner. CI took 21–28 minutes over the runs of 2026-10-31,
`mtl e2e forward + mesh` last in each; Pages took 51–72. A heavy demo job's time
is SwiftShader frame cost, and the same row varies up to 2.5× between runs; the
three slowest rows of one run all drew an EPYC 7763, so rows should be sized for
the slow host (one run; read a few more).

The heavy demos are split into `--groups` rows. Left:

- **puppet's `E` row is the floor** (27–39 minutes, most of it three
  queued-input cases of about 7 minutes each). Split those into a row of their
  own, or cut beats per case.
- **shard's `C,D` row** is next; going lower means making shard's C blocks
  separately selectable, or cheaper.
- **Measure one demo with a smaller `--window-size`** in
  `web/tools/browser-e2e.mjs`, to learn whether SwiftShader is fragment-bound.
  Shrinking it for good moves every pixel-count threshold, so that is the
  owner's call once there is a figure.
- **No share runs H or I without F**, so whether I's teardown checks hold on a
  page F did not reload is unverified.
- **Merge the eight one-minute 2D demo rows** into one looping row, freeing 7
  job slots in the first 12 minutes.
- **The Metal e2e jobs are slow**, mostly under Metal's validation (`mtl e2e`
  took 22 minutes and `forward + mesh` 28 in run 51259064782). Most of a test's
  cost there is opening devices and building pipelines; what is left to cut are
  the per-path equivalence and grass tests, whose scenes are the goldens'. A
  matched before/after run would say what the probe cut saved.
- **The driver enforces no bound of its own,** so a hung demo and a slow one are
  the same red, the job's cap.
- A push fills the account's 20 job slots, and its macOS jobs exceed the 5
  allowed at once.
- A `--groups` run that checks nothing past C's opening prints the shell's
  generic "at least one failed" after the driver's own reason.
- The apt mirror fallback in `.github/actions/apt-packages` (cold cache,
  stalling mirror) has not been seen to run on CI.
- A dispatch is faster only if it names its jobs (`-f jobs=…`).

[Two calls](ci-speed-calls.md) wait on the owner. Ideas not taken:
[CI notes](../notes/ci.md).
