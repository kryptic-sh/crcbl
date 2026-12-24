# D3D12 backend: limits, store ops and untested paths

2026-09-15

`crcbl-dx12` is a deferred backend; CI runs it on WARP.

- `max_sample_count` is still at the seam's floor, though `CheckFeatureSupport`
  answers it per format.
- The shader-visible descriptor heaps do not grow: one of each kind at a fixed
  size (`VIEW_DESCRIPTORS`), then `OutOfDeviceMemory`. A suballocator is a slice
  of its own.
- `StoreOp::Discard` is recorded as a store; the fix is `BeginRenderPass` and
  `DiscardResource`.
- `destroy_image_view` frees the view's descriptor slots at once, on the
  unverified reading that D3D12 consumes RTV and DSV descriptors at record time.
- No test observes that `pipeline_barrier` skips a host-visible buffer.
- The present wait is printed and not asserted
  (`a_windowed_swapchain_presents_paces_and_resizes_on_a_real_hwnd`); WARP
  returned in 2.7 µs, so whether it paces is not shown.
- The swapchain calls `MakeWindowAssociation(DXGI_MWA_NO_ALT_ENTER)` on the
  caller's window, a window-wide effect nothing above the seam can turn off.
- The debug layer's info queue keeps its default message limit and `diagnosis`
  reads without draining, so a run past it would drop new messages (theoretical:
  a healthy run stores none).
