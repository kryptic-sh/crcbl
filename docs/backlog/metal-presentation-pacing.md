# Metal presentation pacing cannot be measured offscreen

2026-09-11

`MTLDrawable::presentedTime` was 0 for all of five presents on a layer never on
screen. Measuring needs a window on a real display, `swapchain.rs`'s present
handler reading `presentedTime` (`objc2-metal`'s `objc2-core-foundation`
feature) and a HAL method to return it. Nothing wants one while every run is
offscreen.
