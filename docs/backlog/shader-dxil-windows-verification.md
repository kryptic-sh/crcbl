# Committed DXIL cannot be regenerated or verified on Windows

2026-09-25

The Windows `dxc` embeds another build number than the pinned Linux one, so its
containers are correct (identical `PSV0` register tables) and fail
`compile-shaders.sh --check`. The way through CI: push, dispatch, and commit the
`dxil/` and `spirv/manifest.txt` from the `regenerated-shaders` artifact.

For `atlas_view.slang::vertexMain` the two compilers' disassembly differed only
in the shader hash and compiler identity, which is not binary equivalence and
covers one entry point. Verify the Windows release asset and explain the
difference before pinning per platform; do not loosen `build.rs::pinned_dxc`'s
match because the source commit agrees.
