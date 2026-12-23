# 70 — Files into modules: Web and CI

**Status:** planned 2026-12-23, on the owner's request. Nothing is done, and
nothing starts until the owner says so. The frame, the sizes and the checks
every area shares are in [62-file-splits.md](62-file-splits.md).

The area is the rest of `web/`, `.github/` and the rest of `tools/`. The WebGPU
files under `web/` are [plan 63](63-file-splits-webgpu.md)'s. It is small. One
test driver needs splitting, one workflow has a split the owner chose earlier
(decision 2 asks again), and the longest workflow is better made shorter than
split.

## What was read

Measured at `c20291c2`.

- Read in full, comment lines removed: `web/tools/browser-e2e.mjs`, `ci.yml`,
  `pages.yml`, `cron.yml`, the two local actions, `dependabot.yml`,
  `web/run-browser-e2e.sh`, `web/build.sh`, `web/engine/shell.js`,
  `web/engine/demo.js`, `tools/x11-display.sh` and the guard scripts
  `tools/check-*.sh`.
- Read in part: the other web runners, `web/tools/build-pages.mjs`,
  `web/jobs/main.js`, `web/engine/storage.js`, the two `run-samples-windowed`
  scripts in `tools/`.
- Outlined by item only: every other JavaScript file of the area, `style.css`,
  the HTML pages. A slice on one of these reads it whole first.

The area holds no tracked Python file.

## The files

Sizes are total lines. Code means lines that are neither blank nor a comment.

| File                          | Lines (code)   | Verdict                                                                                |
| ----------------------------- | -------------- | -------------------------------------------------------------------------------------- |
| `web/tools/browser-e2e.mjs`   | 11,995 (6,435) | Split into a `browser-e2e/` directory beside it (C3 to C6, C9 to C13). Past test limit |
| `.github/workflows/ci.yml`    | 4,489 (2,247)  | Leave as one file and shorten it (C7, C8). Reason below                                |
| `.github/workflows/pages.yml` | 1,396 (446)    | Split: the three verification jobs go to their own workflow (C2)                       |
| `.github/workflows/cron.yml`  | 311 (126)      | Leave: scheduled checks, one trigger                                                   |
| `web/run-browser-e2e.sh`      | 1,484 (645)    | Leave: a test script under 3,000. It runs one gate and judges its log                  |
| `web/engine/shell.js`         | 765 (315)      | Leave the file: the browser half of the window shell. Cut `attachShell` (C15)          |
| `web/engine/demo.js`          | 555 (261)      | Leave the file: it boots a demo page. Cut `bootDemo` (C15)                             |
| `web/engine/storage.js`       | 286            | Leave, provisional: the browser half of `crcbl-store`, in two marked sections          |
| `web/tools/build-pages.mjs`   | 522            | Leave, provisional: renders the pages and checks its own output                        |

The rest are under the limits, and by their headers and outlines each is one
gate, one tool or one page. Every "leave" on a file that was not read in full is
provisional: the slice or change that next opens it reads it whole. That covers
`web/tools/browser-launch.mjs` (769), the largest of the tools: the browser
every gate drives, its process and its DevTools client. `web/style.css` is one
stylesheet. The device suite scripts under `crates/` and `apps/` are outside
this area; see the last section for what they repeat.

### The browser driver

`web/tools/browser-e2e.mjs` stays at its path, since scripts, a Rust test and
many comments name it. It keeps the server, the log files, the order of the
groups and the report. The new modules sit in `browser-e2e/`:

| Module             | Holds                                                                        | About lines |
| ------------------ | ---------------------------------------------------------------------------- | ----------: |
| `fixtures.mjs`     | `riggedPairGlb`                                                              |         330 |
| `expectations.mjs` | `EXPECTATIONS`, a lookup table; imports `fixtures.mjs`                       |       1,850 |
| `options.mjs`      | `fail`, the arguments and what they resolve to, `GROUPS`, `runs`, `EXPECTED` |         200 |
| `harness.mjs`      | `gate`, `check`, `group`, budgets, `until`, `loopFrames`, `sendKey`, HUD     |         400 |
| `page.mjs`         | `CONTROL_PAGE`, `launch`, `preflight`, the canvas samplers and `describe`    |         390 |
| `controls.mjs`     | `focusPoint`, `clickAt`, `pointerGivenBack`, `pressStartKey`                 |         150 |
| `platform.mjs`     | group A                                                                      |         170 |
| `boot.mjs`         | group B and group C's opening                                                |         350 |
| `render.mjs`       | groups D, G and H and the screenshot                                         |         400 |
| `focus.mjs`        | group E                                                                      |         480 |
| `touch.mjs`        | group F                                                                      |         940 |
| `teardown.mjs`     | group I                                                                      |         370 |
| `knobs.mjs`        | the knob panels (alcove, sundial, tide)                                      |         630 |
| `walk.mjs`         | the course walk                                                              |         250 |
| `range.mjs`        | the shooting range, mouse look and loadout                                   |         770 |
| `practice.mjs`     | the practice map                                                             |         230 |
| `zone.mjs`         | `zoneKey`, `tapZoneKey`, the zone keys and torches                           |         240 |
| `fight.mjs`        | the fight and its loot                                                       |         320 |
| `save.mjs`         | the save                                                                     |         250 |
| `settings.mjs`     | the settings screen                                                          |         230 |
| `simulation.mjs`   | the frame budget and determinism                                             |         160 |
| `build-loop.mjs`   | towers' build loop                                                           |         460 |
| `viewer.mjs`       | the dropped document, playing and deforming                                  |         330 |
| `console.mjs`      | the console and `autoexec.cfg`                                               |         580 |

The line counts are estimates from today's blocks.

**The closures are the cost.** The backlog note this plan replaces said that
splitting means handing the driver's closures to a module. They are:

- HUD readers, to `harness.mjs`, with the shared constants: `said`, `hud`,
  `heartbeatMs`, `valuesOf`, `values`, `heldNote`, `latest`, `since`,
  `tickControl`, `tickWindow`.
- Page input, to `controls.mjs`: the four in the table. `zoneKey` and
  `tapZoneKey` go to `zone.mjs`, and `fight.mjs` imports them.
- Values that one group sets and others read, as properties of one `gate`
  object, which `harness.mjs` makes (`hud` and `said` read `consoleLines`
  through it): `browser`, `page`, `url`, `site`, `chosen`, `consoleLines`,
  `deviceErrors`, `pageErrors`, `heartbeat`, `beforeLaunch`, `rect`, `windowMs`,
  `afterOpening`, and `shotPath`, which `render.mjs` sets and the driver's
  closing lines print. A property is read through `gate`, never copied.
- `slowdown`, which group B sets and `until` reads, stays in `harness.mjs` with
  a setter.

**Constants** that one module reads move with it. The ones several read go to
`harness.mjs`: `WALK_ADVANCE_M`, `WALK_STILL_BEATS`, `STATUS_RUNNING`,
`FOCUS_CLICK_INSET`, `LOG_INFO`, `PADDLE_BAND`, `PROVOCATION` and `isRealMiss`.

### Why `ci.yml` stays one file

The release jobs are a second responsibility, and the rule would split them.
Three things were checked against that.

- **One `needs` graph holds it together.** `github-release` needs every gate
  job, and `ci-result` and `tag-release-status` list job ids. A second file can
  only be a reusable workflow, called with that list.
- **It does not solve the size.** Four device suites (`vk-e2e`,
  `vk-e2e-windows`, `dx12-e2e`, `mtl-e2e`) hold more code lines than all the
  release jobs together. Moving suites into reusable workflows renames their
  checks to "caller / job".
- **It cannot be proven before a release.** `github-release`, `publish-crates`,
  `aur-bin`, `brew-tap` and `scoop-bucket` run only on a `v*` tag.

So the file is a list of jobs, and it gets shorter by removing what the jobs
repeat (C7, C8). Decision 1 asks the owner.

### What the workflows repeat

| Repeated                                                                     | Where it belongs                                                                                                                        |
| ---------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------- |
| `setup-rust-toolchain` then `rust-cache`, in most jobs                       | `kryptic-sh/actions`' `rust-setup`, which `wasm32`, `freebsd` and `package` already use (C8)                                            |
| The "Check the browser gate's assumptions" step, in `pages.yml`, `ci.yml`    | A local action, `find-browser`: it knows this repository's gates (C7)                                                                   |
| The four `CRCBL_VK_*` values on every run step of `vk-e2e` and its mesh half | The job's `env` (C7)                                                                                                                    |
| The `MTL_*` blocks of the Metal jobs                                         | Nowhere: the steps differ (`assert` and `nslog`)                                                                                        |
| The golden-diff upload step                                                  | Nowhere: a short call with its own artifact name                                                                                        |
| The dispatch `if:` of each job                                               | Nowhere: each names its own id, and `dispatch-selection` greps `ci.yml` for it                                                          |
| `apt-packages`, `cargo-tool`                                                 | Local actions already. `cargo-tool` stays for the cache `kryptic-sh/actions` lacks ([backlog](../backlog/ci-shared-release-actions.md)) |

The local composite actions get Dependabot updates through the
`/.github/actions/*` entry of `dependabot.yml`.

## Long functions

Over 100 code lines. [Plan 63](63-file-splits-webgpu.md) holds the WebGPU ones.
No shell or PowerShell function, and no `run:` block, is that long. The body of
the driver's `try` block is not a function but is the longest thing here; C9 to
C13 cut it at its groups. A "leave" on a file that was only outlined is
provisional.

| Function                                    | Lines | Cut at, or why not                                                                   |
| ------------------------------------------- | ----: | ------------------------------------------------------------------------------------ |
| `shell.js` `attachShell`                    |   282 | sizing, keyboard and fullscreen, pointer lock and cursor, pointer and touch (C15)    |
| `browser-e2e.mjs` `riggedPairGlb`           |   266 | leave: one fixture file, mostly the glTF JSON                                        |
| `demo.js` `bootDemo`, and `main` inside it  |   231 | the WebGPU refusals, loading, the GPU pump, the frame loop and status, `crcbl` (C15) |
| `worker-gate.mjs` `main`                    |   206 | its five section comments (C16)                                                      |
| `harness/main.js` `main`                    |   176 | pumping a frame, driving one scene (C16)                                             |
| `jobs/main.js` `run`                        |   174 | the plain artifact, the spawn queue, the driven runs (C16)                           |
| `render-harness-e2e.mjs` `main`             |   118 | leave, provisional: one ordered run; later steps read what earlier ones found        |
| `smoke.mjs` `main`                          |   117 | leave, provisional: one boot sequence                                                |
| `check-exports.mjs` `main`, `workerSurface` |   114 | leave, provisional: one list of checks over one artifact each                        |
| `horde-threads-e2e.mjs` `main`              |   104 | leave, provisional: one ordered run                                                  |

## Names

The seven environment variables of [plan 62](62-file-splits.md) are the only
renames (C17). Its table gives the old and new names.

What a developer changes, and what happens to the old name:

- `SITE_DIR`, `THREADED_SITE_DIR`, `THREADED_TARGET_DIR`: use the `CRCBL_WEB_`
  name. The old one is refused by every script that read it, and by
  `browser-e2e.mjs` and `probe-e2e.mjs`.
- `PROFILE`, `PORT`: **the old name is ignored, not refused.** `PROFILE=debug`
  then builds release, and `PORT=9000 web/build.sh --serve` serves on 8000. The
  build lines print the profile and `serve.mjs` prints its address, so a reader
  of the output can tell. The changelog entry says so.
- `CI_USER_UID`, `CI_USER_HOME`: `ci.yml` and `hyprland-ci.sh` change together.
  An old name fails loudly.

Nothing a visitor to the site sees changes. Demo URLs, engine module URLs, query
parameters, the OPFS file names, the `crcbl` object on the page and `CNAME`
stay. There is no service worker and no cache of our own. GitHub Pages serves
every file with `cache-control: max-age=600` and an `etag` (read from the live
site on 2026-12-23), and `web/tools/serve.mjs` sends `no-store`. Engine URLs
carry no version, so for ten minutes after a deploy a browser can mix old and
new files. No slice here moves an export between files the site serves, so no
mix breaks.

Workflow and job names stay, except that the three jobs of C2 appear under a new
workflow's name. CI artifact names (`site`, `web-e2e-<demo>`) stay.

**No status check is required on `main` today.** The repository's rulesets
forbid deletion and non-fast-forward pushes only. So a renamed job blocks no
merge. Job names are still cited in docs, scripts and plans.

## Shell and PowerShell

| Sourced file                          | Sourced by                                              | What passes                                                                                                 |
| ------------------------------------- | ------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------- |
| `tools/nextest-summary.sh`            | the suite runners                                       | `CRCBL_NEXTEST_TESTS_RUN`                                                                                   |
| `tools/vk-validation-log.sh`          | the suite runners, the `.ps1` gate by Git Bash          | functions                                                                                                   |
| `tools/run-sample-golden.sh`          | the apps' golden scripts                                | `CRCBL_SAMPLE_GOLDEN_ROOT`, `CRCBL_SAMPLE_GOLDEN_LOG`                                                       |
| `tools/x11-display.sh`                | the X11, windowed and samples runners                   | takes `REPO_ROOT`; sets `RUNTIME_DIR`, `SCREEN`, `XVFB_PID`, `WM_PID`, `log_tail`; installs the `EXIT` trap |
| `tools/nextest-summary.ps1`           | `run-win32-e2e.ps1`                                     | functions                                                                                                   |
| `crates/crcbl-vk/tests/vulkan-icd.sh` | Vulkan runners, the cross-backend gate, a `ci.yml` step | `crcbl_pin_vk_icd`                                                                                          |

The library functions carry `crcbl_`. The variables of `x11-display.sh` do not,
and stay: none is an environment variable a user sets. It also exports
`X_SERVER_NAME`, which only the sourcing script reads. The export stays: without
it `shellcheck` reports SC2034 on the file (run on a copy).

**What the web runners repeat:** the Node version check, the `Xvfb` start and
stop, reading "N/M checks passed" from a log, and, in the jobs and threads
runners, `expect_fail`, `expect_pass` and `red_run`. C14 puts them in one
sourced file. `tools/x11-display.sh` is not it: its trap and variables are its
own.

**What checks each script:**

- `shellcheck` in the `shell` job covers every tracked `.sh` (the tracked list
  was compared with its globs).
- **No PowerShell file is parsed or linted by any step.** Two run in the Windows
  jobs or the summary test. `tools/run-samples-windowed.ps1` is run by no
  workflow (the backlog's "No sample-level pass in CI"). C1 adds a parse.
- Bash and PowerShell inside `run:` blocks and composite actions is linted by
  nothing. See decision 4.
- `run-mtl-mesh-e2e.sh` and `run-metal-stage-link.sh` are run by no workflow.
  The second also cannot pass today (backlog).

## Rust idiom

This area has no Rust. In JavaScript and shell:

- The driver writes `latest` and `since` three times, the same each time: in the
  walk block, in the range block and before the zone block. `harness.mjs` holds
  one (C9).
- `worker-gate.mjs` defines `pause` again, though `browser-launch.mjs` exports
  it (C16). `web/jobs/main.js` cannot import it.
- `harness/main.js` has its own `readUtf8` beside `web/engine/wasm.js`'s. The
  harness site copies engine files by name, so this follows 63's W15 (C16).
- `check` and `group` are copies in `browser-e2e.mjs` and `probe-e2e.mjs`.
  `docs/notes/browser.md` records that as deliberate. Left.

## Slices, in build order

One coder and one review each. Moves before cuts, renames last. C1 and C2 can
land alone, ahead of the rest of the plan.

1. **C1: two checks that can fail.** (a) The `cargo miri test` runs of
   `cron.yml` that filter by name (`ffi::`, `draw_list::`) fail when no test
   ran; today a filter that matches nothing passes. (b) The `shell` job parses
   every tracked `.ps1` with PowerShell's parser, and fails on an error or an
   empty list. Proof: a wrong filter turns a dispatched `cron.yml` run of the
   branch red, and a planted syntax error a dispatched `shell` job.
2. **C2: the verification jobs into `verify.yml`** (decided by the owner; read
   decision 2 first). `probe-macos` (still `if: false`), `probe-windows` and
   `render-harness` move. `deploy` needs only `build` and `demos`, so these jobs
   never blocked a deploy and still do not.
   - `verify.yml` has the same triggers, `permissions: contents: read` and the
     workflow `env`.
   - Its concurrency group is its own, since a group name is shared across the
     repository's workflows and a copied `pages-…` group would let Pages cancel
     it. The group is per pull request, and per commit elsewhere; only pull
     request runs are cancelled. Per ref on `main`, `cancel-in-progress: false`
     would keep only one pending run and drop the others.
   - The two probes need the `site` artifact, so `verify.yml` builds the site
     too. The setup steps (toolchain, cache, node) become a local action both
     workflows call; each keeps its own `web/build.sh` and upload steps.
   - `tools/check-browser-gate-demos.sh` reads the headless steps from the new
     file, in the same commit. A second commit makes it say that the job holding
     them is disabled, in place of "run by both browser-gate jobs".
   - Text that places these jobs in `pages.yml` moves with them: grep
     `docs/notes/browser.md`, `backends.md` and `rendering.md`, `web/README.md`,
     the backlog, plan 69, `run-probe-e2e.sh`, `run-render-harness-e2e.sh`,
     `probe-e2e.mjs`, the guard's header and the `shell` job's comment.

   Proof: the job bodies compare equal by script; the pull request shows
   `probe-windows` and `render-harness` passing under the new workflow;
   `probe-macos` runs nowhere, so only the comparison covers it. The guard turns
   red with one demo's step removed. Must not break: `deploy`'s `needs`, the
   artifact name, the job names.

3. **C3: the fixture out** (move): `riggedPairGlb` to `fixtures.mjs`. It goes
   first because the viewer row of `EXPECTATIONS` calls it. Proof: the line
   comparison and the viewer's job in `demos`.
4. **C4: `EXPECTATIONS` out** (move). `apps/crcbl-sample-test/src/lib.rs`
   includes the new module in the same commit, and its messages name it. The
   driver's "Add it to EXPECTATIONS in this file" message names the module too.
   The indentation stays, since `gate_block` matches on it. Proof: the line
   comparison, and the tests of the apps that read the gate, in the `linux` job;
   they panic when a block is not found. The tests of `crcbl-sample-test` alone
   do not read the driver's blocks.
5. **C5: the options and the harness out.** `options.mjs` and `harness.mjs`,
   with the shared constants, before anything that calls them: the driver awaits
   at its top level, so a module must not import back from it. `GROUPS` goes
   with the selection that reads it; `tools/check-browser-gate-demos.sh` reads
   its `const GROUPS = [` line, so the line keeps that form and the guard reads
   `options.mjs`, in the same commit. `REPO` is one level deeper there.
   `slowdown` gets its setter. Proof: the check names, as below, and a wrong
   flag still exits with the usage message.
6. **C6: `page.mjs` out** (move). It imports from `options.mjs` and
   `harness.mjs`. Proof: the line comparison and the `demos` jobs.
7. **C7: the repeated steps.** `find-browser` (inputs for the `Xvfb` install and
   for exporting `CRCBL_CHROMIUM`, since the copies differ; the "runner CPU"
   line of `demos` stays, the backlog's timing entries read it), then the Vulkan
   `env` of `vk-e2e` and `vk-e2e-mesh`. Proof: a script resolves the environment
   of every step that had the values, before and after, and finds no difference.
   A job's `env` also reaches the checkout, cache, `apt` and upload steps, which
   read none of the four. The pull request's jobs pass and log the same browser
   path.
8. **C8: `rust-setup`** in the jobs that still pair the two actions, and in C2's
   local action, one commit per file. The `miri` jobs stay
   ([backlog](../backlog/ci-shared-release-actions.md)). `publish-crates` stays
   too, since only a tag runs it. `target` becomes `targets`. Proof: every job
   green, with a dispatch for `build`, which a pull request skips; `RUSTFLAGS`,
   `CARGO_BUILD_WARNINGS` and the toolchain version read the same in a job's
   log. `gh workflow run cron.yml --ref <branch>` covers `win32-ime`. The cache
   restore is read on the second `main` run for `ci.yml`, which saves on `main`
   only; `pages.yml` and `verify.yml` save on any ref, so a branch's second run
   shows theirs.
9. **C9: the `gate` object.** The closures and shared values listed above move
   while the groups are still in the driver.
10. **C10: group C, first half:** `knobs`, `walk`, `range`, `practice`, `zone`,
    one commit each.
11. **C11: group C, second half:** `fight`, `save`, `settings`, `simulation`,
    `build-loop`, `viewer`, `console`, one commit each.
12. **C12: group E returns where it breaks out.** Group E becomes a function in
    the driver that returns whether F, G and H still run, in place of
    `break laterScenarios`; nothing moves. The screenshot and group I run either
    way, as now. Proof: the names are unchanged on a green run. Then
    queued-input recovery is made to fail by a planted edit, before and after,
    with F, G and H selected: `puppet` without `--groups` on a machine with an
    adapter, or a throwaway matrix row with `groups: E,F,G,H`. Both runs fail
    the same "later scenarios executed" checks and run none of F, G or H. No
    committed row can show this: the one `puppet` row with group E selects E
    alone.
13. **C13: the other groups out:** A, B and the opening, D, E, F, G, H, I, one
    commit per module. The `else if (runs('F'))` branch that sets `windowMs`
    when E is not selected stays in the driver, between E and F.

    **Proof of C5 and C9 to C13:** for each demo job, the ordered list of `ok`
    and `FAIL` check names (the detail after the dash cut off) in the `demos`
    log is the same as in the last run on `main` where that job finished. The
    comparison script is shown to fail with one block left out.
    `run-browser-e2e.sh` also requires many checks by name, but not all of them.
    No name shows a lost `windowMs` assignment, so the review reads that branch.

14. **C14: the web runners' shared helpers** into `e2e-lib.sh` under `web/`,
    with `crcbl_` names and a label argument, as `nextest-summary.sh` has.
    `web/build.sh` does not copy `.sh` files to the site. `shellcheck` also
    checks the file alone, so a variable it only sets for its callers needs an
    export or a disable with its reason. Proof: each runner's log is the same
    but for times and display numbers, in `pages.yml`, in `verify.yml` (the
    probe gate on Windows) and in `jobs-worker-e2e`; a helper broken on purpose
    turns a red run's verdict.
15. **C15: cut `attachShell` and `bootDemo`,** in their files. Two crates read
    `shell.js`: `crcbl-webgpu`'s tests want the one writer of the canvas size to
    stay three adjacent statements, and `crcbl-shell`'s web module reads the
    `STATE_` constants. `check-exports.mjs` scans the files for `__crcbl_`
    names, which stay spelled out. Proof: the `linux` tests and the browser
    gates. No gate sends a wheel event or F11, so a script compares the listener
    table before and after; the two WebGPU refusals of `bootDemo` run in no gate
    and are proven by the line comparison.
16. **C16: cut the three gate functions,** then the two idiom items. Proof:
    - `jobs/main.js`: the same `ok` lines in `jobs-worker-e2e`, and its red runs
      still turn red.
    - `worker-gate.mjs`: CI runs it with `--quiet`, which prints no `ok` line.
      The coder builds with `web/build.sh --threads --gate-only` and runs it
      without the flag, before and after, and with each of `--no-stack-pointer`
      and `--no-init-tls`.
    - `harness/main.js`: the same scene table in the `render-harness` legs.
17. **C17: the environment renames,** one commit for the site and target
    variables with their refusals (the driver's is in `options.mjs`; after C2
    the two workflow uses of `SITE_DIR`, in `probe-windows` and
    `render-harness`, are in `verify.yml`, not `pages.yml` as 62's table has it
    today), one for `PROFILE` and `PORT`, one for the `CI_USER_*` pair.
    `Breaking` in the changelog for the developer-facing names. Proof: setting
    each refused name fails the script; the gates pass with the new ones.

## What breaks silently

- **A copy instead of a move in C4.** An `EXPECTATIONS` left in the driver keeps
  the Rust test green while the gate reads another. The slice moves it.
- **A check that stops being made.** A block that is never called reports
  nothing, and only the required names and the name comparison notice.
- **`tools/check-browser-gate-demos.sh` counts a job that never runs.** It
  requires a headless step per demo, and all of them are in `probe-macos`, which
  is `if: false` (backlog).
- **Comments that name `EXPECTATIONS` or a function "in `browser-e2e.mjs`".**
  The path stays, so the citation check passes. C3 to C13 grep the apps, the
  crates, `web/` and `docs/notes/`.
- **The `node --check` step** checks almost nothing until 63's W13, and its
  globs do not reach a subdirectory.
- **A renamed variable left in a developer's shell** (see Names).
- **A job moved out of `ci.yml`** loses its dispatch selection, and a job left
  out of `ci-result`'s `needs` is not in the verdict.
- **The F-only window.** Losing the branch that sets `windowMs` for a run
  without group E changes no check name (C13).
- **A workflow `env` left out of `verify.yml`.** Both moved jobs set
  `shared-key`, so their cache key holds neither the workflow's name nor the
  job's (read from `rust-cache`'s `src/config.ts` at `v2`). It does hash `CARGO`
  and `RUST` variables, so a missing `env` starts a new cache.

`tools/check-gate-printing.sh` and prettier list files by `git ls-files`, whose
pattern reaches the new directory, and `run-browser-e2e.sh`'s staleness check
searches it too.

## Checks

The frame's. This area has no `cargo` gate of its own. Per slice: prettier on
the workflows, scripts and pages touched, `shellcheck`, the guard scripts of the
`shell` job, `tools/check-doc-citations.sh`, and for C4 the workspace's tests,
since the apps' tests are what read the gate.

How a workflow change is proven:

| Change                       | Proof                                                                                                   |
| ---------------------------- | ------------------------------------------------------------------------------------------------------- |
| `ci.yml`, `pages.yml`        | the pull request runs them as the branch has them; `gh workflow run ci.yml -f jobs=…` for one job       |
| `verify.yml`, new            | its `pull_request` trigger; a dispatch works only once the file is on `main`                            |
| `cron.yml`                   | `gh workflow run cron.yml --ref <branch>`; its `report` job runs on the schedule only, so by reading    |
| The release jobs (`v*` only) | only a tag; `rehearse-release` on `main` covers part of them. No slice edits a job that only a tag runs |

Only CI proves the macOS and Windows legs and the Metal values. The browser
gates need Chromium with a WebGPU adapter; where the machine cannot run them,
the pull request does.

## Order against other work

- The areas' order in 62 puts this one last. C1 goes before 67's wayland moves
  and 68's L4, whose tests the miri filters select.
- [Plan 63](63-file-splits-webgpu.md): W13 edits `pages.yml`'s build job, which
  C2 does not move. W15 and C17 both edit `run-render-harness-e2e.sh`, and W25
  and C14 both edit `run-probe-e2e.sh`: 63 goes first.
- [Plan 67](67-file-splits-shell.md) changes the test filters of the Linux suite
  scripts and checks the `input_method` filter; this plan does not. C17 edits
  `hyprland-ci.sh`.
- [Plan 69](69-file-splits-apps.md): A9 edits a comment in `browser-e2e.mjs`, so
  it goes before C3.
- The open pull requests on 2026-12-23: 49 bumps one action in `ci.yml`; 45 and
  46 change manifests. None conflicts beyond a line.

## Left alone, and decisions for the owner

- **The suite scripts under `crates/crcbl/tests/`** repeat each other
  (`run-mesh-e2e.sh` and `run-forward-e2e.sh` differ in two code lines once the
  suite's name is replaced). Each is small and none is past a limit. A sourced
  runner would hold them: a change of its own, after the splits.
- **`wasm-loader.js` and `wasm-loader-threads.js`** are shipped with the site
  but live in `web/tools/`. Moving them changes no URL and helps nothing.

For the owner:

1. **Split `ci.yml`'s publish jobs into a reusable workflow?** Options: leave
   one file; move the five tag-only jobs; also move the device suites.
   Recommended: leave. The first move saves little and only a tag proves it, and
   the second renames checks.
2. **Does the `verify.yml` split still stand?** It was decided on 2026-08-30 and
   confirmed on 2026-09-06. Since 2026-12-22 `ci.yml` cancels superseded pushes,
   because they held the org's shared runners for hours. `verify.yml` as decided
   never cancels a `main` run, so every push queues all three legs, one of them
   on macOS. The legs are short now: in three recent green Pages runs the build
   job took about 3 minutes (135 to 144 s of it the site build, which
   `verify.yml` repeats), `probe-windows` under a minute and each
   `render-harness` leg 4 to 6 minutes. Options: split as decided; split and
   cancel superseded `main` runs as `ci.yml` does, which gives up what the split
   is for; move only `render-harness`, which needs no site; drop C2.
   Recommended: split as decided, once the owner has confirmed it against the
   newer rule.
3. **Require `CI result` on `main`?** Recommended: no, while work is pushed
   straight to `main`, which a required check would refuse.
4. **Add `actionlint`,** which also runs `shellcheck` over `run:` blocks? A new
   tool. Recommended: not for this work.
