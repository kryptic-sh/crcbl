# Parked branch: Plan 66 (Native GPU file splits)

Date: 2026-12-26

Plan 66 (`docs/plan/66-file-splits-native-gpu.md`) is parked on branch
`refactor/plan-66-native-gpu` at commit `20812e55` (branched from `main`
`6c9d4fc7`).

## Current state

- **Slice N1** (`crates/crcbl-hal/src/null/mod.rs` split into `null.rs` plus
  `instance`, `device`, `encoder`, and 9 `device` child modules) is committed as
  a WIP commit (`20812e55`).
- Local static checks (`rustfmt --edition 2024 --check`, doc-citation and
  wrapped-string checks, and a Python move-proof against `null/mod.rs`) passed.
- N1 has **not** yet received independent code review or CI verification.

## What is left

1. Check out `refactor/plan-66-native-gpu` and run independent code review on
   Slice N1 (`20812e55`), fixing any findings and amending or adding a clean
   commit.
2. Complete remaining Plan 66 slices **N2–N26**, retire
   `docs/plan/66-file-splits-native-gpu.md`, update `docs/plan/README.md` and
   `docs/plan/62-file-splits.md`, and remove this backlog item.
3. Open a single PR for Plan 66 to `main`, wait for CI to go green, and
   squash-merge.
4. Remaining file-split plans after Plan 66: Plans 67 (Shell), 68 (Libraries),
   69 (Apps), and 70 (Web & CI).
