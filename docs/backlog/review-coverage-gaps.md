# What the whole-codebase reviews did not read

2026-10-30

Three read-only sweeps (bugs, performance, missing features); the bugs one found
little and nothing was reproduced.

- **Bugs, not reviewed:** crcbl-mtl, crcbl-webgpu, most of crcbl-dx12 and
  crcbl-vk, AppKit and most Win32 shell code, most of crcbl-steam, crcbl-mixer's
  Windows backend and PulseAudio tagstruct, crcbl-input's GameController and
  XInput FFI, crcbl-notify; and the logic of crcbl-ecs, -frame, -render, -hal
  validation, -phys, -nav, -anim, -ui, -app, -client, server snapshot and delta,
  net delta and condition, store settings and saves, and most of crcbl-scene.
- **Performance, not reviewed:** crcbl-webgpu, the Metal and D3D12 frame and
  encoder paths, net, server, client, nav, water, wind, sprite, image decoders,
  store, asset watch, shader GPU cost, samples.
- **Missing features, not reviewed:** hal, the backends, shaders, frame, app,
  console, core, jobs, server, client, store, image, inventory, ragdoll, water,
  wind, greybox, golden, profile, reflect, rand, wl-scanner, mixer, notify and
  `apps/`.
