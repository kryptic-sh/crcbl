# Scope PR CI runs to the jobs a change needs

2026-11-28

Asked by the owner. A pull request runs every job whatever it touches. Not
started.

A first job diffs against the base and maps paths to job ids, fed to the `if:`s
that `workflow_dispatch`'s `jobs` list already uses. Changed crates expand to
reverse dependencies through `cargo metadata`, which a path-filter action
(`dorny/paths-filter`) cannot do, so none is added; `.github/`, `Cargo.lock`,
`rust-toolchain.toml` and `tools/` select everything.

Keep: pushes to `main`, tags and the cron run everything, since EW pins and
releases build from them; a skipped job says why in the run summary; the release
job's `needs` tolerates a skip; `ci-result`'s `allow-skipped` names the scoped
jobs.
