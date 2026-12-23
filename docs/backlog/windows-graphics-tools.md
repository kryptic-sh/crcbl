# The Windows machine has no D3D12 debug layer

2026-10-27

Without the optional Graphics Tools feature `d3d12SDKLayers.dll` is absent, so
local D3D12 suites run with `CRCBL_DX12_VALIDATION=0`, two tests that need the
layer cannot pass, and CI's WARP job is the only validated run. Options: install
the feature; leave it.

Recommendation (not an answer): install it, because D3D12 changes then meet the
validation layer before a push.
