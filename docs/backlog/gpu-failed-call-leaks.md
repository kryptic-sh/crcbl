# A failed GPU call leaves what was made before it

2027-01-02

Found by reading, none reproduced. Each is a small fix with a test on the null
backend.

- **`Presenter::submit_and_present_with` loses the command buffer when `submit`
  fails.** The caller has handed it over, and it joins `in_flight` only after a
  successful submit, so nothing destroys it. The fix is to destroy it on that
  error path. No null injector fails a submit on a healthy device.
- **`wait_for_readback` (`crcbl-app`) keeps the readback handle when
  `poll_readback` errors:** the `?` returns before `destroy_readback`, and
  `submit_present_and_read_back` then destroys the staging buffer under it. The
  timeout return keeps both on purpose. The fix is `destroy_readback` on the
  error.
- **The null backend's `build_ring` keeps the images, views and semaphores it
  had made when a later creation fails,** in `create_swapchain` and in
  `reconfigure_swapchain`. Until it unwinds, a test stepping
  `Recorder::fail_create_after` through a ring cannot ask for no live objects.
- **`Recorder::fail_create_after`'s doc is wrong about swapchains.** It sends
  them to `fail_next_reconfigures`, but `build_ring` calls `create_image` and
  `create_image_view`, so a swapchain's creation and rebuild count against it.
