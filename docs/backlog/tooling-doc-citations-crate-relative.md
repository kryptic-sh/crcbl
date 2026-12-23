# The citation gate misses crate-relative paths

2026-08-27

`tools/check-doc-citations.sh` checks only backtick paths starting with a
top-level directory (and, in Markdown, relative links), so
`crcbl-cli/src/bench.rs` is never checked. Widening it needs a `crcbl-*/` rule
(try `crates/`, then `apps/`) and an opt-out for deliberately external paths,
such as SDK headers.
