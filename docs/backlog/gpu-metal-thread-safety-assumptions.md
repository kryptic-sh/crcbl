# Metal objects used across threads: the assumptions behind DeviceInner

2026-12-27

`crcbl-mtl`'s `DeviceInner` holds Metal and Core Animation objects that
`objc2-metal` and `objc2-quartz-core` 0.3.2 leave unmarked, and its
`unsafe impl Send` and `Sync` rest on assumptions this crate has not settled.
The `SAFETY` comment on `DeviceInner` names each access. Per kind:

- **`MTLCommandBuffer`:** `wait_semaphores_impl` and `wait_for_query_set` call
  `waitUntilCompleted` without the device `Mutex` on clones taken under it,
  while other threads may read `status` or `error` or call
  `encodeSignalEvent:value:` under that lock. The lock is released because
  holding it across the wait would block submitters and signallers.
  `wait_idle_impl` and test-only `fault::Validated::drain` wait on fresh local
  buffers no other thread can reach, and the swapchain present path commits a
  fresh local buffer before `state.track` takes it. Apple's archived Metal
  Programming Guide says "Only one CPU thread can access a command buffer at
  time"
  ([Cmd-Submiss, archived](https://developer.apple.com/library/archive/documentation/Miscellaneous/Conceptual/MetalProgrammingGuide/Cmd-Submiss/Cmd-Submiss.html)),
  which speaks against the assumption rather than settling it. `objc2-metal`
  0.3.2 declares `MTLCommandQueue` `NSObjectProtocol + Send + Sync` and
  `MTLCommandBuffer` only `NSObjectProtocol`. What would settle it: remove the
  concurrent call rather than widen the assumption. Attach a completed handler
  (`addCompletedHandler:`) to each command buffer when committed, waking a
  `Condvar` or channel, and have each waiter block on that Rust-side signal
  instead of `waitUntilCompleted`. The handler can run on a Metal thread, so it
  must take no device lock and do no work beyond the wake; the commit and
  tracking order must keep a waiter from missing a completion that arrives
  before it subscribes.
- **`MTLBuffer` and `MTLTexture`:** `contents` is used only under the state
  `Mutex` (`write_buffer`, readback polling, the visibility query read, the
  bindless table refill and tests). `create_buffer_impl` and `create_image_impl`
  build and label each object locally before inserting it into the state.
  Retained clones leave it for encoder arguments, `MTLBuffer::length`, and
  texture dimension, slice and kind getters in command recording and swapchain
  acquire; `create_image_view` reads its source's properties under the lock.
  Apple's `MTLTexture` overview says most of its characteristics, such as its
  size, type and pixel format, are immutable and only its pixel data is mutable,
  but neither Apple page promises thread safety for these objects and
  `objc2-metal` 0.3.2 leaves both unmarked. What would settle it: Apple
  documentation that these resources may be used concurrently, or a
  ThreadSanitizer-clean run of two threads reading properties and encoding
  against one buffer and texture; otherwise serialise the getters and encoder
  use under the state lock.
- **`MTLCounterSampleBuffer`:** `query_results` calls `resolveCounterRange:`
  under the state `Mutex`, while `resolve_query_set_impl` passes a clone to the
  blit encoder's `resolveCounters:inRange:destinationBuffer:destinationOffset:`
  on an encoder thread outside it, and passes name the buffer through
  `PassSamples` on their encoder threads. `&mut self` on `MetalCommandEncoder`
  keeps one encoder's own recording on one thread but does not exclude a
  `query_results` on another thread resolving the same buffer, or a second
  encoder's pass or resolve naming it. Apple documents no thread safety for this
  object and `objc2-metal` 0.3.2 leaves it unmarked. What would settle it: Apple
  documentation for concurrent sample-buffer use, or a rule that puts the CPU
  resolve and the encoder calls in one serial order (the state lock covers only
  the former).
- **`CAMetalLayer` and `CAMetalDrawable`:** a layer clone is used outside the
  state `Mutex` for `configure_layer` and the blocking `nextDrawable`, and
  `surface_caps_impl` calls `layer_surface_caps` (reading `drawableSize`) under
  the instance `surfaces` lock, not the state `Mutex`. A drawable is used
  outside the state lock for `texture`, the texture's `width` and `height` and
  `addPresentedHandler:`; the fresh local present command buffer's
  `presentDrawable:` takes it, and the presented handler runs on Core
  Animation's thread touching only the Rust `PresentLedger`. Apple's Swift
  interface marks `CAMetalLayer` `Sendable`, so concurrent layer use is not an
  assumption; the thread-affinity limits remain, and `objc2-quartz-core` 0.3.2
  leaves it unmarked. Apple's `CAMetalDrawable` and `MTLDrawable` pages list no
  thread-safety promise, and `objc2-quartz-core` leaves them unmarked:
  concurrent drawable messages are an assumption. Two threads calling
  `acquire_next_frame` on one swapchain is the sharpest case: `crcbl-hal`
  promises nothing there. Its `Device` is `Send + Sync` and its methods take
  `&self`, but `acquire_next_frame` states no exclusivity or concurrency rule,
  and the 2026-09-06 decision that the seam should say an acquire is not
  exclusive is unbuilt ([the backend record](../backends.md), "An acquire is not
  exclusive, and the seam does not say so yet"). The same gap covers a
  `reconfigure_swapchain` beside an acquire and two presents. What would settle
  it: Apple documentation for concurrent `CAMetalDrawable` use, or a
  per-swapchain lock around configuration, acquire and present (not the device
  lock, since `nextDrawable` blocks), plus a HAL rule for concurrent swapchain
  calls.

The marked types in `crcbl-mtl` — `MTLDevice`, `MTLCommandQueue`,
`MTLDepthStencilState`, `MTLSamplerState`, `MTLEvent`, `MTLSharedEvent`,
`MTLLibrary`, `MTLFunction`, `MTLRenderPipelineState` and
`MTLComputePipelineState` — are declared `NSObjectProtocol + Send + Sync` in
`objc2-metal` 0.3.2, so they carry their markers and are not assumptions.
