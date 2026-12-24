# Vulkan's transparent Win32 window has no automated test

2026-11-05

`crcbl-vk`'s `composed` module presents to a transparent Win32 window. The
owner's call on 2026-11-05: it stays as a supported feature, covered by
automated tests like any other path. CI covers its D3D11 half only
(`crcbl-dcomp`'s `shared::tests`); the Vulkan ring has run by hand in pikr, and
`a_shared_texture_cleared_by_vulkan_reads_back_in_d3d11` only on a developer's
GPU with `--run-ignored`.

To close it, write a windowed `crcbl-vk` test, `#[ignore]`d for machines with a
GPU. Running it in CI needs a paid GPU runner, which is the owner's to decide
([the CI notes](../notes/ci.md)): lavapipe on Windows lacks the interop
extensions and Mesa's dozen lacks `maintenance4` (not checked since 2026-11-05).

Also unverified, and not checked since 2026-11-05: NVIDIA and Intel (only AMD
was tried), a one-frame flash during a resize, and what the composed path's
start-up time is made of. The measurements are in
[the backends notes](../notes/backends.md).
