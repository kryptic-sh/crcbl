# Runs owed on the Windows machine with the RX 9060 XT

2026-12-26

A Windows 11 machine with an RX 9060 XT and an integrated AMD GPU can run D3D12
and Vulkan on hardware. It has Graphics Tools (`d3d12SDKLayers.dll`) and the
Vulkan SDK 1.4.363.0 with `VK_LAYER_KHRONOS_validation`. Nothing has loaded the
D3D12 layer there yet, so CI's WARP job is still the only validated D3D12 run.
Report every layer message, also from passing tests. In this order:

1. **The HAL seam suite**, unvalidated, then its capability test 50 times
   ([what is unsettled](gpu-d3d12-hardware-gaps.md)).
2. **D3D12 with `CRCBL_DX12_VALIDATION=1`:** `crcbl-dx12`'s device tests, whose
   two debug-layer self-tests prove that the layer loads, then the seam suite
   with `CRCBL_SEAM_WITHHOLD=all` and without, then mesh, forward and render.
   The owner allows the four window tests there (`CRCBL_DESKTOP_TESTS=1`); leave
   them out of repeated runs.
3. **Vulkan with validation:** the seam, draw-gen, mesh, forward and render
   suites with `CRCBL_VK_SYNC_VALIDATION=1`, and `run-vk-e2e.sh`. Set
   `CRCBL_VK_ICD=hardware`, or that script pins a lavapipe path that Windows
   does not have; it also needs `vulkan-1.dll` on `PATH`. `vk_e2e` ignores
   `CRCBL_ADAPTER`, so check its adapter line. This setup was read from the
   scripts and has not been run.
4. **D3D12 on the integrated GPU:** `CRCBL_ADAPTER=integrated` should select it
   for the suites in `crates/crcbl/tests/`. `crcbl-dx12`'s own device tests
   cannot be pointed at it, since `CRCBL_DX12_ADAPTER` takes only `warp`.

The machine with the RX 7900 XTX had neither the D3D12 layer nor the Vulkan one
under Windows on 2026-10-27, so suites there run with `CRCBL_DX12_VALIDATION=0`
and `vk_e2e` cannot vouch for a run.

Also unrun: `tools/run-samples-windowed.ps1` has never graded a real validation
log on either backend (no CI job runs it), dx12 has no switch that provokes a
violation in a running binary, and whether every sample drops its device before
exit, which the dx12 grading needs, is unchecked (not checked since 2026-10-23).
