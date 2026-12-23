# Metal presentation pacing cannot be measured offscreen

2026-09-11

`MTLDrawable::presentedTime` was 0 for all of five presents on a layer never on
screen. Measuring needs a window on a real display, `swapchain.rs`'s present
handler reading `presentedTime` (`objc2-metal`'s `objc2-core-foundation`
feature) and a HAL method to return it. Nothing wants one while every run is
offscreen.

Nor does a test drive `crcbl`'s `FramePacer` against the detached layer CI's
swapchain tests use, though it can supply a presented sequence: that needs a
frame loop over acquire, present and wait with a real clock.
