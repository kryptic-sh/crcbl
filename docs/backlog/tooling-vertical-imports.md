# Format imports one item per line

2026-12-26

The owner wants `imports_layout = "Vertical"` in every Rust repository, for less
churn on `use a::{b, c}` lines. Stable rustfmt ignores it in `rustfmt.toml` with
a warning and accepts it with `--config` (tried on 1.95.0, 1.98.1 and 1.99.0),
so it comes with a cargo alias:
`fmtv = "fmt --all -- --config imports_layout=Vertical"`. The command is
`cargo fmtv`, and `cargo fmtv --check`.

The shared parts are published: the organisation's rule text in kryptic-sh's
template repository (`1d0aff6`), to sync into `AGENTS.md` with the switch, and
the `rust-checks` action's input `fmt-alias: fmtv` (beside `fmt: 'true'`) in
kryptic-sh/actions v0.11.0, `b4fe760810d1fc982e8ca6da192e37d725064587`. Until
the switch lands, plain `cargo fmt` stays right here.

Here it changed 1,795 files (+37,679 −7,570) at `e50dbc5f`, so do it alone, when
no branch is open: the reformat in a commit of its own, listed in
`.git-blame-ignore-revs`, in one push with the alias, CI's format step, the
hooks and `AGENTS.md`. `crates/crcbl-net/fuzz` is its own workspace and needs
its own run. A crate with an `exclude` list adds `.cargo` and
`.git-blame-ignore-revs` to it. Check the file size limits again afterwards.
