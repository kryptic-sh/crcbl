# The Windows machines have no D3D12 debug layer

2026-10-27

Without the optional Graphics Tools feature `d3d12SDKLayers.dll` is absent, so
local D3D12 suites run with `CRCBL_DX12_VALIDATION=0`, two tests that need the
layer cannot pass, and CI's WARP job is the only validated run. That holds on
the RX 7900 XTX machine and on the RX 9060 XT one (Windows 11). Options: install
the feature; leave it.

The RX 7900 XTX machine lacks the Vulkan validation layer too (no LunarG SDK),
so `vk_e2e` cannot vouch for a run there. The RX 9060 XT machine has it (Vulkan
SDK 1.4.363.0), so Vulkan runs can be validated there.

Recommendation (not an answer): install Graphics Tools, because D3D12 changes
then meet the validation layer before a push.

Also unrun: `tools/run-samples-windowed.ps1` has never graded a real validation
log on either backend (no CI job runs it), dx12 has no switch that provokes a
violation in a running binary, and whether every sample drops its device before
exit, which the dx12 grading needs, is unchecked (not checked since 2026-10-23).
