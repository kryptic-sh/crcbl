# Failed submits and read-backs: what is left

2027-01-02

Found by reading, none reproduced.

- **`OffscreenSetup::read_buffer` destroys submitted objects without idling.**
  When `request_readback` fails after the submit, when the poll errors and when
  it times out, it destroys the command buffer and staging buffer the GPU may
  still be using. The fix is `wait_idle` first, keeping both if that fails, and
  leaving both on a timeout as `wait_for_readback`'s callers do. A null test can
  fail the request and ask for a `WaitedIdle` event before the destroys; the
  timeout takes the whole `READBACK_DEADLINE` to reach.
- **`PendingReadback`'s doc promises what `OffscreenSetup::finish` does not
  do.** It says `finish` frees the command buffer, staging buffer and read-back
  of one dropped before the copy landed, and `draw_and_readback`'s timeout
  relies on it. `finish` idles and destroys the scene, pool, swapchain and
  surface, never those three. The fix is for the setup to keep track of them and
  for `finish` to destroy them, or for the doc to say they go with the device.
- **A failed submit still advances `Presenter`'s `submitted` counter.**
  `submit_and_present_with` adds to it before it submits, so
  `present_to_wait_for` can later name an id that was never presented. At one
  frame in flight that is the next `acquire`, whose pacing wait vk, mtl and dx12
  answer at once for an id above the highest presented, so that frame goes
  unpaced; what a deeper ring's wait does with the gap is unchecked. The fix is
  to store the new value only once the submit succeeded, with a null test
  reading the next `PresentWaited` id after `Recorder::fail_next_submit`.
- **`crcbl-dx12`'s submit can fail with its lists running and unparked.** A
  semaphore `Signal` failure returns before the retire queue holds what the
  lists use, so the presenter's immediate destroy is safe only because the
  device is then lost. Parking before the return would remove the doubt.

Failure paths no test runs:

- **`encoder.finish()` failing** in `Presenter`'s `record_read_back`,
  `GpuContext::begin_screenshot` and `OffscreenSetup::begin_readback` and
  `read_buffer`. The null backend has no injector that fails a sound recording;
  it would take one.
- **`present` failing after the submit** in `begin_readback`, which acquires and
  presents in one call, so no injector can be set between the two. It would take
  one such as `fail_next_present`.
- **`wait_idle` failing** where a failed frame's or read's copy is discarded,
  which keeps the buffers. `Recorder::lose_device` between `begin_readback` and
  `poll` reaches it there with no new injector.
