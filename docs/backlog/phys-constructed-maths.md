# Cross-target determinism: the maths not yet constructed

2026-09-17

`exp`, `powf`, `cosh` and `sinh` are the host's. The `#[expect]` sites:
`sphere_of_influence` (`powf`, `frames.rs`), `exp_neg` (`atmosphere.rs`) and the
Stumpff functions (`orbit.rs`). Trigonometry is constructed only up to
`MAX_ARGUMENT`. Tolerance constants in `character.rs` and `orbit.rs` and
byte-pinned goldens rest on these.
