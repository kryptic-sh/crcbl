# Win32: the loop during long work, and device identity

2026-10-02

The keep-alive (`with_scene_serviced`, `Shell::keep_alive`) keeps a window
answering during a scene load; the viewer, tide and EW use it.

- **Not serviced:** `ForwardRenderer::create_view`, `with_scene_on_path`, which
  has no serviced variant (lantern, alcove, quarry, sundial and tide call it;
  add one when a caller needs it), the engine's own start-up inside `Gpu::open`,
  and the browser's start path. A close request cannot stop a load, and the
  engine has no helper for loading in the background.
- **The floor was one pipeline compile** (313 ms on vk, 361 ms on dx12, cold, RX
  7900 XTX, `heist-sandbox.gltf`), measured 2026-09-23, before the pipelines
  were compiled in parallel rounds, and not since. Declined: async or cached
  pipeline creation. EW's scenes and a contended machine were not measured.
- Of the real window backends only Win32's `keep_alive` is tested
  (`win32_e2e/load.rs`); headless has unit tests.
- **The window freezes during a drag-resize**, on AppKit too, and on Win32
  motion accumulates behind it; drawing through it needs a seam decision.
- **Device ids are unverified on real hardware** (`devices.rs` unit-tests two
  keyboards and a replug): a keyboard's mouse collection and touch's constant id
  are not covered.
- No test shows that a physical display's refresh rate came from the exact
  query; `win32_e2e/window.rs` asserts a plausible range only.
