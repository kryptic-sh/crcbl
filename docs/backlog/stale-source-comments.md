# Stale comments and one rename that waits for a shader edit

2026-12-23

Comments that no longer hold:

- `web/engine/gpu-probe.js`'s header says the engine has no WebGPU backend and
  names `browser-e2e.mjs`; `probe-e2e.mjs` drives it.
- `Probe::channel` and `SurfaceCapsProbe` in `crates/crcbl-webgpu/src/probe.rs`
  say the module goes when a real backend or `impl Instance` arrives; both have.
  Slice W2 of [plan 63](../plan/63-file-splits-webgpu.md) deletes the enum.
- The root `Cargo.toml` comment over the crypto crates says `deny.toml` skips
  `rand_core` by version; it does not.
- `crates/crcbl-cli/Cargo.toml` says the binary links ALSA; the 0.22.0 `.deb`
  needs `libasound2` on arm64 only (cause unverified). `install-packages` does
  not prove ALSA on amd64, and the AUR package's metadata still lists
  `alsa-lib`.
- `crcbl-jobs`' `mailbox.rs` and `ring.rs` call their halves not `Sync`; they
  are, and only the mutable borrows protect the payload.
- `crcbl-core`'s `log/console.rs` says the ring holds records a per-target
  directive silenced; the macros drop those first. Narrow the docs, or keep the
  records and price it.
- `mesh.slang`'s `FragmentOutput` comment names `TransientImageDesc::motion`,
  now `targets::motion`. Shader sources are pinned by hash, so fix it with the
  next artifact rebuild.
- `ssao_upsample_bentless.slang` carries header comments copied from its parent,
  counts included.

With that rebuild, also rename `FRAME_UNIFORMS_SIZE` to `FRAME_UNIFORMS_BYTES`:
comments in `mesh.slang` and `grass.slang` name it.
