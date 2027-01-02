# Metal objects used across threads: the assumptions behind DeviceInner

2026-12-27

The `unsafe impl Send` and `Sync` on `crcbl-mtl`'s `DeviceInner` rest on the
assumptions below, on types `objc2-metal` and `objc2-quartz-core` 0.3.2 leave
unmarked. Its `SAFETY` comment names each access. All are open:

- **`MTLCommandBuffer`:** `waitUntilCompleted` runs without the device lock
  while other threads read `status` or `error` or call
  `encodeSignalEvent:value:`. Apple speaks against it: "Only one CPU thread can
  access a command buffer at time"
  ([Metal Programming Guide, archived](https://developer.apple.com/library/archive/documentation/Miscellaneous/Conceptual/MetalProgrammingGuide/Cmd-Submiss/Cmd-Submiss.html)).
  To settle: wake waiters from `addCompletedHandler:` instead. The handler takes
  no device lock and only wakes, and no waiter may miss a completion that
  arrives before it subscribes.
- **`MTLBuffer` and `MTLTexture`:** retained clones are read (`length`, texture
  getters) and encoded outside the lock. To settle: Apple documentation or a
  ThreadSanitizer-clean two-thread run, else do both under the lock.
- **`MTLCounterSampleBuffer`:** `resolveCounterRange:` under the lock does not
  exclude an encoder's pass or `resolveCounters:` on the same buffer, nor do two
  encoders exclude each other. To settle: Apple documentation, or one serial
  order for the CPU resolve and the encoder calls.
- **`CAMetalDrawable`:** messages are sent to it outside the lock, beside the
  presented handler on Core Animation's thread. To settle: Apple documentation,
  or a per-swapchain lock around configuration, acquire and present (not the
  device lock, since `nextDrawable` blocks).
- **`crcbl-hal` states no concurrency rule for swapchain calls:** two acquires
  on one swapchain, a reconfigure beside an acquire, or two presents. The
  2026-09-06 decision to say an acquire is not exclusive is unbuilt
  ([the backend record](../backends.md), "An acquire is not exclusive, and the
  seam does not say so yet").
