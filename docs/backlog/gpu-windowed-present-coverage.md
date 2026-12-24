# Windowed present and present feedback: what no run observes

2026-09-06

What CI's windowed runs never reach (`crates/crcbl/tests/windowed_e2e.rs`,
llvmpipe under Xvfb):

- `AcquiredFrame::suboptimal` handling is not asserted, `OutOfDate` recovery is
  deliberately not exercised, and the per-slot acquire fence is observed only
  through validation.
- No test asks a Vulkan window for a format it does not offer: the refusal is
  unit-tested and run offscreen. D3D12's is run on a real window
  (`a_descriptor_flip_discard_rejects_is_refused_before_dxgi_sees_it`).

Present feedback and pacing:

- **No CI leg runs `vkWaitForPresentKHR`:** lavapipe has no
  `VK_KHR_present_wait`, on Linux or Windows. By hand it passed on radv, NVIDIA
  and Intel ANV (2026-10-24).
- **`Device::display_timing` has only ever answered `Unknown`**, on every driver
  tried ([the measurement](../notes/backends.md)). dx12, Metal and WebGPU answer
  it by construction. So of `Pacing::resolve`'s inputs only `(Auto, Unknown)`
  has run for real; the rebuild onto `Adaptive` for a `Variable` or `Stepped`
  display is argued, not measured, and `Stepped` resolving to `Adaptive` is a
  judgement. It needs a VRR panel under a compositor that reports a cadence.
  Untried: Hyprland on DRM, and `vkGetPastPresentationTimingEXT`.
- `NullDevice::display_timing` returns `Unknown` too, so no engine test drives
  `Fixed`, `Variable` or `Stepped` into `settle_pacing`.
