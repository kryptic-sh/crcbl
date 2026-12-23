# The shadow-filter rewrite costs RDNA3 Vulkan about 8% with many lights

2026-10-27

Writing the sun's cascade filters once made Intel's forward pass 6 to 19% faster
and D3D12 on the RX 7900 XTX level or faster, but `lights-fit` on that card's
Vulkan went 0.319 to 0.345 ms (+8.3%), `specular-lights-fit` +4.9%. Options:
keep it; revert it; gate it on the adapter.

Recommendation (not an answer): keep it, because it saves 1 to 2 ms a frame on
the Intel GPU, the weakest target, against about 0.025 ms here.
