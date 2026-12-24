# Metal: presented sRGB, granted features and untested command replay

2026-09-11

- **No test reads the encoded bytes off a presented drawable.** The drawable
  test checks the layer's configuration; dx12's
  `a_windowed_swapchain_presents_paces_and_resizes_on_a_real_hwnd` is the
  template.
- **`MetalDevice::open` reports its adapter's features and limits whole**, where
  vk and dx12 grant only what was asked and narrow the limits to it. Fix:
  `DeviceDesc::granted` with limits derived from it, and a test like dx12's
  `a_d3d12_device_reports_only_what_it_asked_for`. Until then the seam suite
  takes the anisotropy ceiling from `caps().features`, not `caps().limits`.
- `precise` does not reach MSL or WGSL, so the two geometry stages could
  contract differently there. Not seen.
- The deferred render command list's replay order is tested nowhere off macOS
  (the copy it takes of push-constant bytes is, by the seam suite's
  `exercise_push_constants_on_graphics`).
- No test shows that a GPU-side wait orders two submissions: the one there is
  shows that a wait does not wedge the queue and that a host signal opens it.
- What the window server does with a `PreMultiplied` layer is unread: no test
  reads the screen (not checked since 2026-10-17).
- A packaged bundle will need `LSMinimumSystemVersion` (`MACOS_FLOOR`); the
  engine packages none yet.
