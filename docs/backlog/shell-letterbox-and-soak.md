# No letterboxing in the engine, and no X11 resize soak

2026-09-24

- **The engine does not letterbox:** `AspectRatio::fit` has no caller outside
  its own crate. The samples have no need of it, since asteroids and breakout
  widen the camera to fit, so there is no consumer, and no golden of a
  letterboxed frame.
- **No soak on X11:** nothing in `run-x11-e2e.sh` resizes, toggles fullscreen
  and changes scale for long enough to find a leak or a stuck swapchain.
