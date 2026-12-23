# Cross-target determinism: the maths not yet constructed

2026-09-17

`exp`, `powf`, `cosh` and `sinh` are the host's. The `#[expect]` sites:
`sphere_of_influence` (`powf`, `frames.rs`), `exp_neg` (`atmosphere.rs`) and the
Stumpff functions (`orbit.rs`). Trigonometry is constructed only up to
`MAX_ARGUMENT`. Tolerance constants in `character.rs` and `orbit.rs` and
byte-pinned goldens rest on these.

**`crcbl-audio` has no deny** and calls `powf`, `sin`, `exp` and `cos`
(`spatial.rs`, `synth.rs`, and the occlusion gain). Route them through
`crcbl_core::trig` and constructed `exp`/`powf`, then give the crate its own
`clippy.toml`, shown red first. Until then no cross-platform audio golden may
pin bytes: the first one failed on macOS and Windows.
