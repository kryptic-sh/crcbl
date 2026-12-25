# Local gate runs fill the disk

2026-11-02

The full local gate builds every profile and target into one `target/`, and its
incremental caches grow without bound: on 2026-11-01 and 11-02 `target/debug`
reached 171 GB and 271 GB on mxaddict-pc, the root disk filled twice, and
`No space left on device` read as a compile failure. `cargo clean --profile dev`
freed it each time.

Options: `CARGO_INCREMENTAL=0` for gate runs; clean `target/debug/incremental`
at the start of a full gate; check free space before a gate and stop with a
clear message (which leaves the cleaning by hand).

Recommendation (not an answer): the clean at the start of a full gate, with the
free-space check, because the incremental caches are what grows without bound
and the other build output stays.

Since then `[profile.dev]` keeps line tables only (`debug = "line-tables-only"`,
with `CARGO_PROFILE_DEV_DEBUG=full` when a debugger needs variables) and
`[profile.dev.package."*"]` drops debug info on third-party crates, reducing
dev/test binary size and linker disk I/O. That does not bound the incremental
cache's growth, so the options above stay open for the owner.
