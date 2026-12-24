# Small cleanups that reviews found

2026-08-01

None is a bug. Each is still in the tree on 2026-12-24.

- `crcbl-shell`'s `wayland/data_device.rs` builds a throwaway `data::Offer` for
  `destroy_offer`.
- `crcbl-vk` has three teardown sweeps: `destroy_trash`, `Drop` and
  `build_swapchain`'s unwind.
- `crcbl-hal` writes its handle aliases and `ObjectKind`'s parallel lists by
  hand (`resource.rs`, `null/record.rs`).
- `crcbl-net`'s `ConditionSimulator::send_reliable` and `send_unreliable` repeat
  one preamble and epilogue, and `condition.rs` has timing tests that sleep on
  the wall clock.
- `RenderGraph::physical_buffer_count` has no caller; `Schedule::debug_draw` is
  called by tests only.
- `crcbl-store`'s `replay.rs` keeps an unused `_start_tick`.
- `ClipboardContent::into_bytes` is used by the X11 e2e only.
- `crcbl-audio`'s `AudioEvent::range` is read only by its encoder and tests.
- `crcbl-phys`'s `solve_quadratic` treats `a <= f64::EPSILON` as zero. Its doc
  calls that a noise floor; whether it depends on scale was not re-examined.
- `apps/sandbox` parses `--pacing` and `--fps` itself, beside `crcbl::args`.
- `InitialClaim::Tracked` shares its name with a private `Tracked` struct in the
  frame graph.
- `crcbl-hal`'s hand-written list of `Command` variants is held by an exhaustive
  `match` in a test; folding it is optional.
- `prepass_stats` is a wrapping counter nobody clears (documented).
- `crcbl-webgpu`'s `MEMORY_*` codes are the one table not named for its enum,
  `MemoryLocation`; `__crcbl_web_gpu_reply_pending` is exported and no shim
  reads it.
- The demos' `savedLabel: 'Nothing'` can be `''` (`demo.js` shows nothing for an
  empty label); `demo-window.html` labels hud's canvas "game" and tells it about
  audio it has none of.
- The CI steps named "Draw a frame through ForwardRenderer" draw three scenes,
  one of them through it.
- `mesh_cluster.slang`'s `group_is_live` is only a range check now; removing it
  drops a binding and renumbers the ones after.
- `CRCBL_GPU=webgpu`'s refusal is tested through `request_open_backend`, not the
  variable (`set_var` is unsafe; a CLI test could set it on a child).
- `crcbl crpix` leaks sheet names to fill the `&'static str`s of its library's
  `Options`; a lifetime there is the fix, and a breaking change.
