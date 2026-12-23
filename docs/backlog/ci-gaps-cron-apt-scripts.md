# CI gaps found by reading

2026-12-23

None reproduced or fixed.

- **A failed `audit` or `win32-ime` job opens no issue**: `report` in
  `.github/workflows/cron.yml` needs only `deny` and `miri`, and its issue text
  names only those.
- **`apt-packages` can be cut off before its last retry**: its worst case is 600
  s, past the 8-minute step cap of several callers; its comment and error
  message name other budgets. Callers capped at 10 minutes have no margin.
- **`run-metal-stage-link.sh` cannot pass**: it requires `slangc` 2026.14 while
  `compile-shaders.sh` and CI pin 2026.18.2. Nothing runs it.
- **`tools/check-browser-gate-demos.sh` counts a job that never runs**: every
  `--headless` step it wants is in `probe-macos`, which is `if: false`. Fixed by
  slice C2 of [plan 70](../plan/70-file-splits-web-and-ci.md).
- **Nothing runs `web/tools/error-scope-bench.mjs`**, so commit `7a0d6ee`'s
  figures for per-flush error scopes are the only ones.
- **`decoder-fuzz` installs ALSA headers it has no use for:** `ci.yml`'s comment
  says the fuzz crate reaches `crcbl-audio`, and
  `crates/crcbl-net/fuzz/Cargo.lock` holds no `crcbl-audio`, `cpal` or `alsa`.
  Not checked: that the job passes without the step.
