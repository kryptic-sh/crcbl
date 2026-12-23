# Adapter choice: what is unbuilt or unverified

2026-10-19

- `Instance::display_adapter` answers `None` on macOS: it needs
  `CGDirectDisplayCopyCurrentMetalDevice` matched by `registryID`. On Wayland
  the per-surface feedback and later feedback changes are not read, so a window
  on another GPU's output may be misnamed. X11's DRI3 path is not in CI (Xvfb
  has none).
- Not seen: a hybrid laptop (which adapter DXGI lists the panel under, a MUX
  switch), an iGPU driving the display on Windows, an Intel or NVIDIA adapter
  under the DXGI memory rule, an external output wired to the dGPU.
- D3D12's display query reads the outputs known at `Dx12Instance::open`; a
  monitor moved later answers `None` or the old adapter. Unverified.
- A D3D12 adapter that will not open is listed and refuses at `adapter_caps`;
  `adapter::select` with no pin still takes the first listed.
- **GPU choice:** no test covers `Presenter::finish`'s `Stale` when the saved
  adapter cannot present, or the reopen after a refused device on a one-driver
  instance; dropping D3D12's LUID fast path turns no test red.
- **`present::display_driver`:** not verified on a laptop with runtime D3 on
  (the point is that the dGPU sleeps), and a driver whose library name
  `vendor_hint` does not know may be loaded needlessly.
- Linux has no software fallback of its own, and no whole app has run on WARP.
- The D3D12 presenter resize fix is covered on WARP only in CI; a transparent
  composition swapchain resized after presenting and a reserving bar are not
  covered, and its debug-layer check has not been seen to fail.
