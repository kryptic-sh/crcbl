# Published crates: `crcbl new`'s dependency and missing READMEs

2026-10-16

- `crcbl new` scaffolds a path dependency on an engine checkout
  (`crates/crcbl-cli/src/new.rs`). The crates are on crates.io, so a version
  dependency is the natural default, and the packaged binary has no checkout.
  Its module docs and a message a user sees still say the engine is not on
  crates.io.
- No crate sets `readme`, so each crates.io page has no README.
