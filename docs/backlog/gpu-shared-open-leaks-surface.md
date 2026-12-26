# A failed presenter open leaks its surface

2026-12-23

Read from the code, not reproduced (`crcbl-app/src/present/open.rs`,
`crcbl-app/src/present/adapter_walk.rs`).

- `SharedGpu::open` hands its surface to `Presenter::finish`, which returns on a
  failed `create_swapchain` or `create_semaphore` without destroying it; the
  shared instance lives on, so nothing else does. When the semaphore fails, the
  swapchain is left too.
- `Presenter::start_device` returns without `destroy_surface` when
  `swapchain_config` or `request_device` fails. The native backends lose nothing
  there, since the instance is dropped (read in `crcbl-vk`); on WebGPU nothing
  sends `DestroySurface`, so the replayer keeps its canvas context.

Slice E15 of [plan 65](../plan/65-file-splits-engine.md) cuts `start_device` and
keeps its behaviour, so each of these is a change of its own.
