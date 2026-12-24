# `curve25519-dalek` 5.1.0 does not build on its avx512 backend

2026-12-14

Found while moving past RUSTSEC-2026-0620; read from source, no build was run
(upstream not checked since 2026-12-14).

`vartime_triple_base.rs` imports a precomputed table under `avx512ifma` without
the `precomputed-tables` gate its sibling has, and the workspace drops that
feature (`x25519-dalek` has `default-features = false`). The avx512 backend is
picked on x86_64 with rustc 1.89 or newer when the target features include
`avx512ifma` and `avx512vl` (for example `-C target-cpu=native`). CI is not
affected; a developer's native build on such a CPU, and users of the published
crates, are.

The workspace's `sha2` floor ("0.11.2") also still lets a downstream resolve a
yanked version; raising it is optional.

Options: enable `x25519-dalek`'s `precomputed-tables` (reverses the size trade
documented in the root `Cargo.toml`); document "no `target-cpu=native` until
upstream gates the import", with an optional CI build of `crcbl-net` for those
features; or report it upstream (a one-line `cfg`) and take the next release.

Recommendation (not an answer): report upstream and document the limit until it
is fixed, because CI and the shipped binaries do not select that backend.
