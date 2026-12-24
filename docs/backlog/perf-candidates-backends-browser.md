# Backend recording and browser glue: unpriced candidates

2026-09-17

[Parked](perf-review-parked.md).

- **Vulkan `pipeline_barrier`** and render-pass opening build arrays per call.
- **Vulkan retirement:** `poll_retire` collects unsubmitted references even with
  nothing parked, and submission clones each recording's reference vector.
- **D3D12 encoders** create a command allocator and list every time; keep
  retired pairs keyed on the fence, as Vulkan does.
- **Vulkan blocking waits hold the device mutex** (`acquire_next_frame`,
  `wait_until_presented`): a vsync stall once a worker calls the device.
- **WebGPU replies:** each tracker clones its payload out of the decoded batch.
  `gpu-replay.js`'s query read expands mapped values into an array first;
  writing the `BigUint64Array` view directly priced 7.3 to 1.6 us for 512.
- **`shell.js` `syncCursor`** decodes the CSS string before comparing it.
- **Browser event pump** drains into a temporary vector per nonempty batch;
  Wayland, Win32 and AppKit hand their raw event vectors to `translate`, losing
  capacity. Win32 and AppKit must end the shared borrow before calling out.
- **Loading:** `Exposure::new` creates and destroys a shader module per entry
  point; module creation copies the SPIR-V words.
- **Metal and D3D12** (deferred backends): `bind_group` builds dynamic-offset
  and reference vectors per bind, Metal's `bytes_changed` allocates on change,
  and a persistent D3D12 upload mapping is untried.
- **Browser uploads are staging copies** (WebGPU has no persistent mapping);
  their cost was never measured (not checked since 2026-08-13).
