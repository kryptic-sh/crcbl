# Published crates' tests read files outside their package

2026-11-03

EW found that `cargo test --lib` on crates.io's `crcbl-shell` does not compile:
a test in its `web` module does `include_str!` of `web/engine/shell.js`, which
the package does not carry. The same holds in `crcbl-webgpu` (`web/engine/*.js`,
`crcbl-hal` sources), `crcbl-render` (shader sources), `crcbl-image` and
`crcbl-font` (fonts under `crcbl-ui`), `crcbl-wl-scanner`'s parity test and
`crcbl`'s wind e2e. Library builds are fine; inferred from publish verifying
them, not checked file by file.

Options: accept (tests run from the repository only); copy each fixture into the
package that tests it, with a drift test; gate the cross-crate tests behind a
cfg the repository sets.

Recommendation (not an answer): the cfg, because it lets the published crates'
tests compile without a second copy of any file.
