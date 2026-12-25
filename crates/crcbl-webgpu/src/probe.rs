//! The round trip, driven from JavaScript, so that a browser can be asked
//! whether it works.
//!
//! Everything else in this crate is checked without a browser: the encoding
//! against a committed fixture, the transport against a synthetic
//! `WebAssembly.Memory`, the reply format against the same fixture read the
//! other way. **None of that can call `navigator.gpu`**, which is the one thing
//! this slice added and the one thing no node tool can reach. So there has to be
//! an entry point a page can drive end to end — encode a request, let the
//! replayer answer it, read what came back — and this module is it.
//!
//! # What it is, plainly
//!
//! An observation point, not a backend. It owns a [`StreamChannel`] so that a
//! page with no backend running can still drive one.
//!
//! **The backend has arrived, and only the native half refuses.**
//! `crcbl::backend`'s registry entry for
//! [`BackendKind::WebGpu`](crcbl_hal::BackendKind::WebGpu) answers
//! `WEBGPU_NOT_IMPLEMENTED` on native, but on `wasm32` — the only target a
//! demo runs on — it opens a real
//! [`WebGpuInstanceOpen`](crate::WebGpuInstanceOpen), which installs a channel
//! of its own. So inside a demo this module's [`install`] finds a live channel
//! and refuses rather than fights, and the transport exports below answer `0`
//! there. That `0` is the backend holding the channel, not the backend being
//! absent.
//!
//! **What it is still for is the page that has no backend to ask**: the probe
//! harness calls `navigator.gpu` through the exports below before any engine
//! start-up, which is the one thing no node tool can reach. It goes when
//! nothing drives that page any more, taking its exports with it.
//!
//! # Exports
//!
//! | Symbol | Signature (wasm) | Meaning |
//! | --- | --- | --- |
//! | [`__crcbl_web_gpu_probe_adapters`](shim::__crcbl_web_gpu_probe_adapters) | `() -> i32` | Encode one enumeration and register its wait. `1`, or `0` if there was no room or another channel is installed. |
//! | [`__crcbl_web_gpu_probe_state`](shim::__crcbl_web_gpu_probe_state) | `() -> i32` | Drain whatever JS has committed and answer one of the `PROBE_*` codes. |
//! | [`__crcbl_web_gpu_probe_text_ptr`](shim::__crcbl_web_gpu_probe_text_ptr) | `() -> i32` | Where the adapter's name, or the reason there is none, starts. |
//! | [`__crcbl_web_gpu_probe_text_len`](shim::__crcbl_web_gpu_probe_text_len) | `() -> i32` | How long it is, in UTF-8 bytes. |
//! | [`__crcbl_web_gpu_probe_features_lo`](shim::__crcbl_web_gpu_probe_features_lo) | `() -> i32` | Low 32 bits of the granted adapter's [`Features`]. |
//! | [`__crcbl_web_gpu_probe_features_hi`](shim::__crcbl_web_gpu_probe_features_hi) | `() -> i32` | High 32 bits of the same. |
//! | [`__crcbl_web_gpu_probe_max_image_2d`](shim::__crcbl_web_gpu_probe_max_image_2d) | `() -> i32` | The granted adapter's [`Limits::max_image_2d`](crcbl_hal::Limits::max_image_2d). |
//! | [`__crcbl_web_gpu_probe_limit_count`](shim::__crcbl_web_gpu_probe_limit_count) | `() -> i32` | How many scalars a [`Limits`](crcbl_hal::Limits) flattens into, which is the length of the index order below. **The one count for the adapter's rows and the device's alike**, since the flattening belongs to the struct and not to the reply that carried it, and it answers the same before anything is granted or opened. |
//! | [`__crcbl_web_gpu_probe_limit_lo`](shim::__crcbl_web_gpu_probe_limit_lo) | `(i32) -> i32` | Low 32 bits of the granted adapter's limit scalar at `index`. `0` for an out-of-range index, and `0` is a legal value for every row. |
//! | [`__crcbl_web_gpu_probe_limit_hi`](shim::__crcbl_web_gpu_probe_limit_hi) | `(i32) -> i32` | High 32 bits of the same scalar. Zero on every row the seam declares `u32` or `f32`. |
//! | [`__crcbl_web_gpu_probe_device`](shim::__crcbl_web_gpu_probe_device) | `() -> i32` | Encode one device request for the adapter that was granted, and register its wait. `1`, or `0` if nothing has been granted yet, there was no room, or another channel is installed. |
//! | [`__crcbl_web_gpu_probe_device_state`](shim::__crcbl_web_gpu_probe_device_state) | `() -> i32` | Drain, and answer one of the `DEVICE_*` codes. |
//! | [`__crcbl_web_gpu_probe_device_reason_ptr`](shim::__crcbl_web_gpu_probe_device_reason_ptr) | `() -> i32` | Where the reason no device opened starts. Empty when one did. |
//! | [`__crcbl_web_gpu_probe_device_reason_len`](shim::__crcbl_web_gpu_probe_device_reason_len) | `() -> i32` | How long it is, in UTF-8 bytes. |
//! | [`__crcbl_web_gpu_probe_device_features_lo`](shim::__crcbl_web_gpu_probe_device_features_lo) | `() -> i32` | Low 32 bits of the **opened device's** [`Features`]. |
//! | [`__crcbl_web_gpu_probe_device_features_hi`](shim::__crcbl_web_gpu_probe_device_features_hi) | `() -> i32` | High 32 bits of the same. |
//! | [`__crcbl_web_gpu_probe_device_max_image_2d`](shim::__crcbl_web_gpu_probe_device_max_image_2d) | `() -> i32` | The opened device's [`Limits::max_image_2d`](crcbl_hal::Limits::max_image_2d). |
//! | [`__crcbl_web_gpu_probe_device_limit_lo`](shim::__crcbl_web_gpu_probe_device_limit_lo) | `(i32) -> i32` | Low 32 bits of the **opened device's** limit scalar at `index`, in the index order below and counted by [`__crcbl_web_gpu_probe_limit_count`](shim::__crcbl_web_gpu_probe_limit_count). `0` for an out-of-range index, and `0` is a legal value for every row. |
//! | [`__crcbl_web_gpu_probe_device_limit_hi`](shim::__crcbl_web_gpu_probe_device_limit_hi) | `(i32) -> i32` | High 32 bits of the same scalar. Zero on every row the seam declares `u32` or `f32`. |
//! | [`__crcbl_web_gpu_probe_surface`](shim::__crcbl_web_gpu_probe_surface) | `(i32) -> i32` | Encode one [`CreateSurface`](crate::Command::CreateSurface) against [`PROBE_SURFACE`], naming the canvas that `canvas_id` is the page's registry key for. `1`, or `0` if the probe is re-entered or another channel is installed. |
//! | [`__crcbl_web_gpu_probe_buffer`](shim::__crcbl_web_gpu_probe_buffer) | `(i32) -> i32` | Encode one [`CreateBuffer`](crate::Command::CreateBuffer) against [`PROBE_BUFFER`], of `size` bytes. `1`, or `0` if no device has opened, the probe is re-entered, or another channel is installed. |
//! | [`__crcbl_web_gpu_probe_image`](shim::__crcbl_web_gpu_probe_image) | `(i32, i32, i32) -> i32` | Encode one [`CreateImage`](crate::Command::CreateImage) against [`PROBE_IMAGE`], of `width` by `height` texels with `mip_levels` levels. `1`, or `0` if no device has opened, the probe is re-entered, or another channel is installed. |
//! | [`__crcbl_web_gpu_probe_image_view`](shim::__crcbl_web_gpu_probe_image_view) | `() -> i32` | Encode one [`CreateImageView`](crate::Command::CreateImageView) against [`PROBE_IMAGE_VIEW`], viewing [`PROBE_IMAGE`]. `1`, or `0` on the same three conditions. |
//! | [`__crcbl_web_gpu_probe_sampler`](shim::__crcbl_web_gpu_probe_sampler) | `() -> i32` | Encode one [`CreateSampler`](crate::Command::CreateSampler) against [`PROBE_SAMPLER`], with [`PROBE_SAMPLER_DESC`]. `1`, or `0` on the same three conditions. |
//! | [`__crcbl_web_gpu_probe_bind_group_layout`](shim::__crcbl_web_gpu_probe_bind_group_layout) | `() -> i32` | Encode one [`CreateBindGroupLayout`](crate::Command::CreateBindGroupLayout) against [`PROBE_BIND_GROUP_LAYOUT`], with [`PROBE_BIND_GROUP_LAYOUT_DESC`]. `1`, or `0` on the same three conditions. |
//! | [`__crcbl_web_gpu_probe_bind_group`](shim::__crcbl_web_gpu_probe_bind_group) | `() -> i32` | Encode one frame — a layout, its resources, and a [`CreateBindGroup`](crate::Command::CreateBindGroup) against [`PROBE_BIND_GROUP`] with [`PROBE_BIND_GROUP_DESC`]. `1`, or `0` on the same three conditions. |
//! | [`__crcbl_web_gpu_probe_shader_module`](shim::__crcbl_web_gpu_probe_shader_module) | `() -> i32` | Encode one [`CreateShaderModule`](crate::Command::CreateShaderModule) against [`PROBE_SHADER_MODULE`] with [`PROBE_SHADER_MODULE_DESC`]. `1`, or `0` on the same three conditions. |
//! | [`__crcbl_web_gpu_probe_pipeline_layout`](shim::__crcbl_web_gpu_probe_pipeline_layout) | `() -> i32` | Encode one frame — a bind-group layout and a [`CreatePipelineLayout`](crate::Command::CreatePipelineLayout) against [`PROBE_PIPELINE_LAYOUT`] built from it. `1`, or `0` on the same three conditions. |
//! | [`__crcbl_web_gpu_probe_compute_pipeline`](shim::__crcbl_web_gpu_probe_compute_pipeline) | `() -> i32` | Encode one frame — a compute shader module, a pipeline layout, and a [`CreateComputePipeline`](crate::Command::CreateComputePipeline) against [`PROBE_COMPUTE_PIPELINE`] built from both. `1`, or `0` on the same three conditions. |
//! | [`__crcbl_web_gpu_probe_graphics_pipeline`](shim::__crcbl_web_gpu_probe_graphics_pipeline) | `() -> i32` | Encode one frame — a vertex-plus-fragment shader module, an empty pipeline layout, and a [`CreateGraphicsPipeline`](crate::Command::CreateGraphicsPipeline) against [`PROBE_GRAPHICS_PIPELINE`] built from both. `1`, or `0` on the same three conditions. |
//! | [`__crcbl_web_gpu_probe_surface_caps`](shim::__crcbl_web_gpu_probe_surface_caps) | `() -> i32` | Encode one [`SurfaceCaps`](crate::Command::SurfaceCaps) and register its wait. `1`, or `0` if there was no room or another channel is installed. |
//! | [`__crcbl_web_gpu_probe_surface_caps_state`](shim::__crcbl_web_gpu_probe_surface_caps_state) | `() -> i32` | Drain, and answer one of the `CAPS_*` codes. |
//! | [`__crcbl_web_gpu_probe_surface_caps_reason_ptr`](shim::__crcbl_web_gpu_probe_surface_caps_reason_ptr) | `() -> i32` | Where the reason the query answered nothing starts. Empty when it answered. |
//! | [`__crcbl_web_gpu_probe_surface_caps_reason_len`](shim::__crcbl_web_gpu_probe_surface_caps_reason_len) | `() -> i32` | How long it is, in UTF-8 bytes. |
//! | [`__crcbl_web_gpu_probe_surface_caps_cause`](shim::__crcbl_web_gpu_probe_surface_caps_cause) | `() -> i32` | Which [`SurfaceCapsFailure`](crate::SurfaceCapsFailure) refused it, as [`crate::tag::surface_caps_failure_code`] spells it. |
//! | [`__crcbl_web_gpu_probe_surface_caps_format`](shim::__crcbl_web_gpu_probe_surface_caps_format) | `() -> i32` | The surface's [`preferred_format`](crcbl_hal::SurfaceCaps::preferred_format), as [`crate::tag::format_code`] spells it. |
//! | [`__crcbl_web_gpu_probe_surface_caps_present_modes`](shim::__crcbl_web_gpu_probe_surface_caps_present_modes) | `() -> i32` | One bit per mode offered, at `1 <<` its [`crate::tag::present_mode_code`]. |
//! | [`__crcbl_web_gpu_probe_surface_caps_has_extent`](shim::__crcbl_web_gpu_probe_surface_caps_has_extent) | `() -> i32` | `1` if the surface reported a [`current_extent`](crcbl_hal::SurfaceCaps::current_extent), `0` if it reported none. |
//! | [`__crcbl_web_gpu_probe_readback`](shim::__crcbl_web_gpu_probe_readback) | `() -> i32` | Encode one frame — an image, its view, a host buffer, an encoder, a clear-only render pass, the copy, finish, submit, and a `request_readback` against [`PROBE_READBACK`]. `1`, or `0` if no device has opened, the probe is re-entered, or another channel is installed. |
//! | [`__crcbl_web_gpu_probe_readback_poll`](shim::__crcbl_web_gpu_probe_readback_poll) | `() -> i32` | Poll the readback once. `1` when a poll is on the stream, `0` when there is nothing to poll for. |
//! | [`__crcbl_web_gpu_probe_readback_state`](shim::__crcbl_web_gpu_probe_readback_state) | `() -> i32` | Drain, and answer one of the `READBACK_*` codes. |
//! | [`__crcbl_web_gpu_probe_readback_reason_ptr`](shim::__crcbl_web_gpu_probe_readback_reason_ptr) | `() -> i32` | Where the reason the readback stopped starts. Empty unless the state is [`READBACK_FAILED`] or [`READBACK_UNDECODABLE`]. |
//! | [`__crcbl_web_gpu_probe_readback_reason_len`](shim::__crcbl_web_gpu_probe_readback_reason_len) | `() -> i32` | How long it is, in UTF-8 bytes. |
//! | [`__crcbl_web_gpu_probe_readback_bytes_ptr`](shim::__crcbl_web_gpu_probe_readback_bytes_ptr) | `() -> i32` | Where the cleared pixels start, once [`__crcbl_web_gpu_probe_readback_state`](shim::__crcbl_web_gpu_probe_readback_state) answers [`READBACK_READY`]. |
//! | [`__crcbl_web_gpu_probe_readback_bytes_len`](shim::__crcbl_web_gpu_probe_readback_bytes_len) | `() -> i32` | How many bytes there are, or `0` if the readback has not answered. |
//! | [`__crcbl_web_gpu_probe_draw`](shim::__crcbl_web_gpu_probe_draw) | `() -> i32` | Encode one frame — a red-triangle pipeline, a pass that clears to [`PROBE_DRAW_CLEAR`] then binds and draws it, the copy, and a `request_readback` against [`PROBE_DRAW_READBACK`]. `1`, or `0` if no device has opened, the probe is re-entered, or another channel is installed. |
//! | [`__crcbl_web_gpu_probe_draw_poll`](shim::__crcbl_web_gpu_probe_draw_poll) | `() -> i32` | Poll the draw's readback once. `1` when a poll is on the stream, `0` when there is nothing to poll for. |
//! | [`__crcbl_web_gpu_probe_draw_state`](shim::__crcbl_web_gpu_probe_draw_state) | `() -> i32` | Drain, and answer one of the `DRAW_*` codes. |
//! | [`__crcbl_web_gpu_probe_draw_reason_ptr`](shim::__crcbl_web_gpu_probe_draw_reason_ptr) | `() -> i32` | Where the reason the draw readback stopped starts. Empty unless the state is [`DRAW_FAILED`] or [`DRAW_UNDECODABLE`]. |
//! | [`__crcbl_web_gpu_probe_draw_reason_len`](shim::__crcbl_web_gpu_probe_draw_reason_len) | `() -> i32` | How long it is, in UTF-8 bytes. |
//! | [`__crcbl_web_gpu_probe_draw_bytes_ptr`](shim::__crcbl_web_gpu_probe_draw_bytes_ptr) | `() -> i32` | Where the drawn pixels start, once [`__crcbl_web_gpu_probe_draw_state`](shim::__crcbl_web_gpu_probe_draw_state) answers [`DRAW_READY`]. |
//! | [`__crcbl_web_gpu_probe_draw_bytes_len`](shim::__crcbl_web_gpu_probe_draw_bytes_len) | `() -> i32` | How many bytes there are, or `0` if the draw has not answered. |
//! | [`__crcbl_web_gpu_probe_compute`](shim::__crcbl_web_gpu_probe_compute) | `() -> i32` | Encode one frame — a compute pipeline that writes [`PROBE_DISPATCH_PATTERN`] into a storage buffer, a pass that binds and dispatches it, the copy to a host buffer, and a `request_readback` against [`PROBE_DISPATCH_READBACK`]. `1`, or `0` if no device has opened, the probe is re-entered, or another channel is installed. |
//! | [`__crcbl_web_gpu_probe_compute_poll`](shim::__crcbl_web_gpu_probe_compute_poll) | `() -> i32` | Poll the dispatch's readback once. `1` when a poll is on the stream, `0` when there is nothing to poll for. |
//! | [`__crcbl_web_gpu_probe_compute_state`](shim::__crcbl_web_gpu_probe_compute_state) | `() -> i32` | Drain, and answer one of the `COMPUTE_*` codes. |
//! | [`__crcbl_web_gpu_probe_compute_reason_ptr`](shim::__crcbl_web_gpu_probe_compute_reason_ptr) | `() -> i32` | Where the reason the dispatch readback stopped starts. Empty unless the state is [`COMPUTE_FAILED`] or [`COMPUTE_UNDECODABLE`]. |
//! | [`__crcbl_web_gpu_probe_compute_reason_len`](shim::__crcbl_web_gpu_probe_compute_reason_len) | `() -> i32` | How long it is, in UTF-8 bytes. |
//! | [`__crcbl_web_gpu_probe_compute_bytes_ptr`](shim::__crcbl_web_gpu_probe_compute_bytes_ptr) | `() -> i32` | Where the dispatched bytes start, once [`__crcbl_web_gpu_probe_compute_state`](shim::__crcbl_web_gpu_probe_compute_state) answers [`COMPUTE_READY`]. |
//! | [`__crcbl_web_gpu_probe_compute_bytes_len`](shim::__crcbl_web_gpu_probe_compute_bytes_len) | `() -> i32` | How many bytes there are, or `0` if the dispatch has not answered. |
//! | [`__crcbl_web_gpu_probe_dispatch_indirect`](shim::__crcbl_web_gpu_probe_dispatch_indirect) | `() -> i32` | Encode one frame — the dispatch probe's frame with the workgroup counts read out of a buffer: a `write_buffer` fills the args with a `1, 1, 1` decoy and the real [`PROBE_DISPATCH_INDIRECT_COUNTS`] at [`PROBE_DISPATCH_INDIRECT_ARGS_OFFSET`], and a compute pass dispatches off them. `1`, or `0` if no device has opened, the probe is re-entered, or another channel is installed. |
//! | [`__crcbl_web_gpu_probe_dispatch_indirect_poll`](shim::__crcbl_web_gpu_probe_dispatch_indirect_poll) | `() -> i32` | Poll the indirect dispatch's readback once. `1` when a poll is on the stream, `0` when there is nothing to poll for. |
//! | [`__crcbl_web_gpu_probe_dispatch_indirect_state`](shim::__crcbl_web_gpu_probe_dispatch_indirect_state) | `() -> i32` | Drain, and answer one of the `DISPATCH_INDIRECT_*` codes. |
//! | [`__crcbl_web_gpu_probe_dispatch_indirect_reason_ptr`](shim::__crcbl_web_gpu_probe_dispatch_indirect_reason_ptr) | `() -> i32` | Where the reason the indirect dispatch's readback stopped starts. Empty unless the state is [`DISPATCH_INDIRECT_FAILED`] or [`DISPATCH_INDIRECT_UNDECODABLE`]. |
//! | [`__crcbl_web_gpu_probe_dispatch_indirect_reason_len`](shim::__crcbl_web_gpu_probe_dispatch_indirect_reason_len) | `() -> i32` | How long it is, in UTF-8 bytes. |
//! | [`__crcbl_web_gpu_probe_dispatch_indirect_bytes_ptr`](shim::__crcbl_web_gpu_probe_dispatch_indirect_bytes_ptr) | `() -> i32` | Where the workgroup tally starts, once [`__crcbl_web_gpu_probe_dispatch_indirect_state`](shim::__crcbl_web_gpu_probe_dispatch_indirect_state) answers [`DISPATCH_INDIRECT_READY`]. |
//! | [`__crcbl_web_gpu_probe_dispatch_indirect_bytes_len`](shim::__crcbl_web_gpu_probe_dispatch_indirect_bytes_len) | `() -> i32` | How many bytes there are, or `0` if the indirect dispatch has not answered. |
//! | [`__crcbl_web_gpu_probe_copychain`](shim::__crcbl_web_gpu_probe_copychain) | `() -> i32` | Encode one frame — a dispatch that fills a storage buffer with [`PROBE_COPYCHAIN_PATTERN`], a buffer→image copy into a texture, an image→image copy to a second texture, an image→buffer copy out to a host buffer, and a `request_readback` against [`PROBE_COPYCHAIN_READBACK`]. `1`, or `0` if no device has opened, the probe is re-entered, or another channel is installed. |
//! | [`__crcbl_web_gpu_probe_copychain_poll`](shim::__crcbl_web_gpu_probe_copychain_poll) | `() -> i32` | Poll the copy chain's readback once. `1` when a poll is on the stream, `0` when there is nothing to poll for. |
//! | [`__crcbl_web_gpu_probe_copychain_state`](shim::__crcbl_web_gpu_probe_copychain_state) | `() -> i32` | Drain, and answer one of the `COPYCHAIN_*` codes. |
//! | [`__crcbl_web_gpu_probe_copychain_reason_ptr`](shim::__crcbl_web_gpu_probe_copychain_reason_ptr) | `() -> i32` | Where the reason the copy chain readback stopped starts. Empty unless the state is [`COPYCHAIN_FAILED`] or [`COPYCHAIN_UNDECODABLE`]. |
//! | [`__crcbl_web_gpu_probe_copychain_reason_len`](shim::__crcbl_web_gpu_probe_copychain_reason_len) | `() -> i32` | How long it is, in UTF-8 bytes. |
//! | [`__crcbl_web_gpu_probe_copychain_bytes_ptr`](shim::__crcbl_web_gpu_probe_copychain_bytes_ptr) | `() -> i32` | Where the copied bytes start, once [`__crcbl_web_gpu_probe_copychain_state`](shim::__crcbl_web_gpu_probe_copychain_state) answers [`COPYCHAIN_READY`]. |
//! | [`__crcbl_web_gpu_probe_copychain_bytes_len`](shim::__crcbl_web_gpu_probe_copychain_bytes_len) | `() -> i32` | How many bytes there are, or `0` if the copy chain has not answered. |
//! | [`__crcbl_web_gpu_probe_fill`](shim::__crcbl_web_gpu_probe_fill) | `() -> i32` | Encode one frame — a dispatch that fills a storage buffer with [`PROBE_FILL_PATTERN`], a `clear_buffer` over its first half, the copy to a host buffer, and a `request_readback` against [`PROBE_FILL_READBACK`]. `1`, or `0` if no device has opened, the probe is re-entered, or another channel is installed. |
//! | [`__crcbl_web_gpu_probe_fill_poll`](shim::__crcbl_web_gpu_probe_fill_poll) | `() -> i32` | Poll the fill probe's readback once. `1` when a poll is on the stream, `0` when there is nothing to poll for. |
//! | [`__crcbl_web_gpu_probe_fill_state`](shim::__crcbl_web_gpu_probe_fill_state) | `() -> i32` | Drain, and answer one of the `FILL_*` codes. |
//! | [`__crcbl_web_gpu_probe_fill_reason_ptr`](shim::__crcbl_web_gpu_probe_fill_reason_ptr) | `() -> i32` | Where the reason the fill readback stopped starts. Empty unless the state is [`FILL_FAILED`] or [`FILL_UNDECODABLE`]. |
//! | [`__crcbl_web_gpu_probe_fill_reason_len`](shim::__crcbl_web_gpu_probe_fill_reason_len) | `() -> i32` | How long it is, in UTF-8 bytes. |
//! | [`__crcbl_web_gpu_probe_fill_bytes_ptr`](shim::__crcbl_web_gpu_probe_fill_bytes_ptr) | `() -> i32` | Where the filled bytes start, once [`__crcbl_web_gpu_probe_fill_state`](shim::__crcbl_web_gpu_probe_fill_state) answers [`FILL_READY`]. |
//! | [`__crcbl_web_gpu_probe_fill_bytes_len`](shim::__crcbl_web_gpu_probe_fill_bytes_len) | `() -> i32` | How many bytes there are, or `0` if the fill probe has not answered. |
//! | [`__crcbl_web_gpu_probe_present`](shim::__crcbl_web_gpu_probe_present) | `(i32) -> i32` | Encode one frame — a surface on the canvas `canvas_id` names, an **sRGB** swapchain configured on it, the acquired frame, a pass that clears the acquired view to [`PROBE_PRESENT_COLOR`], the copy, submit, present, and a `request_readback` against [`PROBE_PRESENT_READBACK`]. `1`, or `0` if no device has opened, the probe is re-entered, or another channel is installed. |
//! | [`__crcbl_web_gpu_probe_present_poll`](shim::__crcbl_web_gpu_probe_present_poll) | `() -> i32` | Poll the present probe's readback once. `1` when a poll is on the stream, `0` when there is nothing to poll for. |
//! | [`__crcbl_web_gpu_probe_present_state`](shim::__crcbl_web_gpu_probe_present_state) | `() -> i32` | Drain, and answer one of the `PRESENT_*` codes. |
//! | [`__crcbl_web_gpu_probe_present_reason_ptr`](shim::__crcbl_web_gpu_probe_present_reason_ptr) | `() -> i32` | Where the reason the present readback stopped starts. Empty unless the state is [`PRESENT_FAILED`] or [`PRESENT_UNDECODABLE`]. |
//! | [`__crcbl_web_gpu_probe_present_reason_len`](shim::__crcbl_web_gpu_probe_present_reason_len) | `() -> i32` | How long it is, in UTF-8 bytes. |
//! | [`__crcbl_web_gpu_probe_present_bytes_ptr`](shim::__crcbl_web_gpu_probe_present_bytes_ptr) | `() -> i32` | Where the presented bytes start, once [`__crcbl_web_gpu_probe_present_state`](shim::__crcbl_web_gpu_probe_present_state) answers [`PRESENT_READY`]. |
//! | [`__crcbl_web_gpu_probe_present_bytes_len`](shim::__crcbl_web_gpu_probe_present_bytes_len) | `() -> i32` | How many bytes there are, or `0` if the present probe has not answered. |
//! | [`__crcbl_web_gpu_probe_reconfigure`](shim::__crcbl_web_gpu_probe_reconfigure) | `(i32) -> i32` | Encode one frame — a surface on the canvas `canvas_id` names, a swapchain configured `Rgba8Unorm`, that swapchain reconfigured `Bgra8Unorm`, the acquired frame, a pass that clears it to [`PROBE_RECONFIG_COLOR`], the copy, submit, present, and a `request_readback` against [`PROBE_RECONFIG_READBACK`]. `1`, or `0` if no device has opened, the probe is re-entered, or another channel is installed. |
//! | [`__crcbl_web_gpu_probe_reconfigure_poll`](shim::__crcbl_web_gpu_probe_reconfigure_poll) | `() -> i32` | Poll the reconfigure probe's readback once. `1` when a poll is on the stream, `0` when there is nothing to poll for. |
//! | [`__crcbl_web_gpu_probe_reconfigure_state`](shim::__crcbl_web_gpu_probe_reconfigure_state) | `() -> i32` | Drain, and answer one of the `RECONFIG_*` codes. |
//! | [`__crcbl_web_gpu_probe_reconfigure_reason_ptr`](shim::__crcbl_web_gpu_probe_reconfigure_reason_ptr) | `() -> i32` | Where the reason the reconfigure readback stopped starts. Empty unless the state is [`RECONFIG_FAILED`] or [`RECONFIG_UNDECODABLE`]. |
//! | [`__crcbl_web_gpu_probe_reconfigure_reason_len`](shim::__crcbl_web_gpu_probe_reconfigure_reason_len) | `() -> i32` | How long it is, in UTF-8 bytes. |
//! | [`__crcbl_web_gpu_probe_reconfigure_bytes_ptr`](shim::__crcbl_web_gpu_probe_reconfigure_bytes_ptr) | `() -> i32` | Where the reconfigured bytes start, once [`__crcbl_web_gpu_probe_reconfigure_state`](shim::__crcbl_web_gpu_probe_reconfigure_state) answers [`RECONFIG_READY`]. |
//! | [`__crcbl_web_gpu_probe_reconfigure_bytes_len`](shim::__crcbl_web_gpu_probe_reconfigure_bytes_len) | `() -> i32` | How many bytes there are, or `0` if the reconfigure probe has not answered. |
//! | [`__crcbl_web_gpu_probe_indirect`](shim::__crcbl_web_gpu_probe_indirect) | `() -> i32` | Encode one frame — the draw probe's pipeline, a `write_buffer` filling an indirect-args buffer with [`PROBE_INDIRECT_ARGS_BYTES`] and an index buffer with [`PROBE_INDIRECT_INDEX_BYTES`], a pass that clears to [`PROBE_INDIRECT_CLEAR`] then binds the pipeline and index buffer and records a `drawIndexedIndirect`, the copy, and a `request_readback` against [`PROBE_INDIRECT_READBACK`]. `1`, or `0` if no device has opened, the probe is re-entered, or another channel is installed. |
//! | [`__crcbl_web_gpu_probe_indirect_poll`](shim::__crcbl_web_gpu_probe_indirect_poll) | `() -> i32` | Poll the indirect draw's readback once. `1` when a poll is on the stream, `0` when there is nothing to poll for. |
//! | [`__crcbl_web_gpu_probe_indirect_state`](shim::__crcbl_web_gpu_probe_indirect_state) | `() -> i32` | Drain, and answer one of the `INDIRECT_*` codes. |
//! | [`__crcbl_web_gpu_probe_indirect_reason_ptr`](shim::__crcbl_web_gpu_probe_indirect_reason_ptr) | `() -> i32` | Where the reason the indirect draw readback stopped starts. Empty unless the state is [`INDIRECT_FAILED`] or [`INDIRECT_UNDECODABLE`]. |
//! | [`__crcbl_web_gpu_probe_indirect_reason_len`](shim::__crcbl_web_gpu_probe_indirect_reason_len) | `() -> i32` | How long it is, in UTF-8 bytes. |
//! | [`__crcbl_web_gpu_probe_indirect_bytes_ptr`](shim::__crcbl_web_gpu_probe_indirect_bytes_ptr) | `() -> i32` | Where the drawn pixels start, once [`__crcbl_web_gpu_probe_indirect_state`](shim::__crcbl_web_gpu_probe_indirect_state) answers [`INDIRECT_READY`]. |
//! | [`__crcbl_web_gpu_probe_indirect_bytes_len`](shim::__crcbl_web_gpu_probe_indirect_bytes_len) | `() -> i32` | How many bytes there are, or `0` if the indirect draw has not answered. |
//! | [`__crcbl_web_gpu_probe_depth`](shim::__crcbl_web_gpu_probe_depth) | `() -> i32` | Encode one frame — a [`Format::D32Float`] atlas and a view of it, a pass whose only attachment is that view cleared to [`PROBE_DEPTH_CLEAR`] and stored, an image→buffer copy of its [`ImageAspect::DEPTH`] plane, and a `request_readback` against [`PROBE_DEPTH_READBACK`]. `1`, or `0` if no device has opened, the probe is re-entered, or another channel is installed. |
//! | [`__crcbl_web_gpu_probe_depth_poll`](shim::__crcbl_web_gpu_probe_depth_poll) | `() -> i32` | Poll the depth readback once. `1` when a poll is on the stream, `0` when there is nothing to poll for. |
//! | [`__crcbl_web_gpu_probe_depth_state`](shim::__crcbl_web_gpu_probe_depth_state) | `() -> i32` | Drain, and answer one of the `DEPTH_*` codes. |
//! | [`__crcbl_web_gpu_probe_depth_reason_ptr`](shim::__crcbl_web_gpu_probe_depth_reason_ptr) | `() -> i32` | Where the reason the depth readback stopped starts. Empty unless the state is [`DEPTH_FAILED`] or [`DEPTH_UNDECODABLE`]. |
//! | [`__crcbl_web_gpu_probe_depth_reason_len`](shim::__crcbl_web_gpu_probe_depth_reason_len) | `() -> i32` | How long it is, in UTF-8 bytes. |
//! | [`__crcbl_web_gpu_probe_depth_bytes_ptr`](shim::__crcbl_web_gpu_probe_depth_bytes_ptr) | `() -> i32` | Where the depth plane starts, once [`__crcbl_web_gpu_probe_depth_state`](shim::__crcbl_web_gpu_probe_depth_state) answers [`DEPTH_READY`]. |
//! | [`__crcbl_web_gpu_probe_depth_bytes_len`](shim::__crcbl_web_gpu_probe_depth_bytes_len) | `() -> i32` | How many bytes there are, or `0` if the depth probe has not answered. |
//! | [`__crcbl_web_gpu_probe_stencil`](shim::__crcbl_web_gpu_probe_stencil) | `() -> i32` | Encode one frame — an `Rgba8Unorm` target and a [`Format::D24UnormS8Uint`] one, a pipeline comparing the stencil plane [`CompareOp::Equal`](crcbl_hal::CompareOp::Equal) against whatever the pass last set, a pass that clears the plane to [`PROBE_STENCIL_CLEARED`] and draws twice with `set_stencil_reference` before each, the copy, and a `request_readback` against [`PROBE_STENCIL_READBACK`]. `1`, or `0` if no device has opened, the probe is re-entered, or another channel is installed. |
//! | [`__crcbl_web_gpu_probe_stencil_poll`](shim::__crcbl_web_gpu_probe_stencil_poll) | `() -> i32` | Poll the stencil readback once. `1` when a poll is on the stream, `0` when there is nothing to poll for. |
//! | [`__crcbl_web_gpu_probe_stencil_state`](shim::__crcbl_web_gpu_probe_stencil_state) | `() -> i32` | Drain, and answer one of the `STENCIL_*` codes. |
//! | [`__crcbl_web_gpu_probe_stencil_reason_ptr`](shim::__crcbl_web_gpu_probe_stencil_reason_ptr) | `() -> i32` | Where the reason the stencil readback stopped starts. Empty unless the state is [`STENCIL_FAILED`] or [`STENCIL_UNDECODABLE`]. |
//! | [`__crcbl_web_gpu_probe_stencil_reason_len`](shim::__crcbl_web_gpu_probe_stencil_reason_len) | `() -> i32` | How long it is, in UTF-8 bytes. |
//! | [`__crcbl_web_gpu_probe_stencil_bytes_ptr`](shim::__crcbl_web_gpu_probe_stencil_bytes_ptr) | `() -> i32` | Where the drawn pixels start, once [`__crcbl_web_gpu_probe_stencil_state`](shim::__crcbl_web_gpu_probe_stencil_state) answers [`STENCIL_READY`]. |
//! | [`__crcbl_web_gpu_probe_stencil_bytes_len`](shim::__crcbl_web_gpu_probe_stencil_bytes_len) | `() -> i32` | How many bytes there are, or `0` if the stencil probe has not answered. |
//! | [`__crcbl_web_gpu_probe_msaa_samples`](shim::__crcbl_web_gpu_probe_msaa_samples) | `() -> i32` | The opened device's [`Limits::max_sample_count`](crcbl_hal::Limits::max_sample_count) — what [`__crcbl_web_gpu_probe_msaa`](shim::__crcbl_web_gpu_probe_msaa) decides on. `0` if no device has opened. |
//! | [`__crcbl_web_gpu_probe_msaa`](shim::__crcbl_web_gpu_probe_msaa) | `() -> i32` | Encode one frame — a [`PROBE_MSAA_SAMPLES`]-sample colour target and a single-sampled one, a buffer→image prime filling the second with [`PROBE_MSAA_POISON_BYTES`], a pass with **no draws** that clears the first to [`PROBE_MSAA_CLEAR_BYTES`] and names the second in [`ColorAttachment::resolve`], the copy, and a `request_readback` against [`PROBE_MSAA_READBACK`]. `1`, or `0` if no device has opened, the device reports fewer than [`PROBE_MSAA_SAMPLES`] samples, the probe is re-entered, or another channel is installed. |
//! | [`__crcbl_web_gpu_probe_msaa_poll`](shim::__crcbl_web_gpu_probe_msaa_poll) | `() -> i32` | Poll the resolve's readback once. `1` when a poll is on the stream, `0` when there is nothing to poll for. |
//! | [`__crcbl_web_gpu_probe_msaa_state`](shim::__crcbl_web_gpu_probe_msaa_state) | `() -> i32` | Drain, and answer one of the `MSAA_*` codes. |
//! | [`__crcbl_web_gpu_probe_msaa_reason_ptr`](shim::__crcbl_web_gpu_probe_msaa_reason_ptr) | `() -> i32` | Where the reason the MSAA readback stopped starts. Empty unless the state is [`MSAA_FAILED`] or [`MSAA_UNDECODABLE`]. |
//! | [`__crcbl_web_gpu_probe_msaa_reason_len`](shim::__crcbl_web_gpu_probe_msaa_reason_len) | `() -> i32` | How long it is, in UTF-8 bytes. |
//! | [`__crcbl_web_gpu_probe_msaa_bytes_ptr`](shim::__crcbl_web_gpu_probe_msaa_bytes_ptr) | `() -> i32` | Where the resolved texels start, once [`__crcbl_web_gpu_probe_msaa_state`](shim::__crcbl_web_gpu_probe_msaa_state) answers [`MSAA_READY`]. |
//! | [`__crcbl_web_gpu_probe_msaa_bytes_len`](shim::__crcbl_web_gpu_probe_msaa_bytes_len) | `() -> i32` | How many bytes there are, or `0` if the MSAA probe has not answered. |
//! | [`__crcbl_web_gpu_probe_occlusion`](shim::__crcbl_web_gpu_probe_occlusion) | `() -> i32` | Encode one frame — a [`PROBE_OCCLUSION_QUERIES`]-query [`QueryKind::Occlusion`] set, a `QUERY_RESOLVE` destination filled with [`PROBE_OCCLUSION_SENTINEL`], the reset and the resolve over it, the copy, a `request_readback` against [`PROBE_OCCLUSION_READBACK`], and a `query_results` ask reading the same queries the other way. `1`, or `0` if no device has opened, the probe is re-entered, or another channel is installed. |
//! | [`__crcbl_web_gpu_probe_occlusion_poll`](shim::__crcbl_web_gpu_probe_occlusion_poll) | `() -> i32` | Poll the occlusion readback once. `1` when a poll is on the stream, `0` when there is nothing to poll for. |
//! | [`__crcbl_web_gpu_probe_occlusion_state`](shim::__crcbl_web_gpu_probe_occlusion_state) | `() -> i32` | Drain, and answer one of the `OCCLUSION_*` codes. |
//! | [`__crcbl_web_gpu_probe_occlusion_reason_ptr`](shim::__crcbl_web_gpu_probe_occlusion_reason_ptr) | `() -> i32` | Where the reason the occlusion readback stopped starts. Empty unless the state is [`OCCLUSION_FAILED`] or [`OCCLUSION_UNDECODABLE`]. |
//! | [`__crcbl_web_gpu_probe_occlusion_reason_len`](shim::__crcbl_web_gpu_probe_occlusion_reason_len) | `() -> i32` | How long it is, in UTF-8 bytes. |
//! | [`__crcbl_web_gpu_probe_occlusion_bytes_ptr`](shim::__crcbl_web_gpu_probe_occlusion_bytes_ptr) | `() -> i32` | Where the resolved values start, once [`__crcbl_web_gpu_probe_occlusion_state`](shim::__crcbl_web_gpu_probe_occlusion_state) answers [`OCCLUSION_READY`]. |
//! | [`__crcbl_web_gpu_probe_occlusion_bytes_len`](shim::__crcbl_web_gpu_probe_occlusion_bytes_len) | `() -> i32` | How many bytes there are, or `0` if the occlusion probe has not answered. |
//! | [`__crcbl_web_gpu_probe_occlusion_values_state`](shim::__crcbl_web_gpu_probe_occlusion_values_state) | `() -> i32` | Drain, and answer one of the `OCCLUSION_VALUES_*` codes — where the **direct read** has got to. |
//! | [`__crcbl_web_gpu_probe_occlusion_values_ptr`](shim::__crcbl_web_gpu_probe_occlusion_values_ptr) | `() -> i32` | Where that read's values start, one little-endian `u64` per query. |
//! | [`__crcbl_web_gpu_probe_occlusion_values_len`](shim::__crcbl_web_gpu_probe_occlusion_values_len) | `() -> i32` | How many bytes there are. **Zero is a failed read**, not an empty success. |
//! | [`__crcbl_web_gpu_probe_timestamp_supported`](shim::__crcbl_web_gpu_probe_timestamp_supported) | `() -> i32` | Whether the opened device has the browser's `timestamp-query`, as `1` or `0`. Read this before asking. |
//! | [`__crcbl_web_gpu_probe_timestamp`](shim::__crcbl_web_gpu_probe_timestamp) | `() -> i32` | Encode a compute pass whose descriptor names two timestamp queries, submit it, and ask for both values. |
//! | [`__crcbl_web_gpu_probe_timestamp_state`](shim::__crcbl_web_gpu_probe_timestamp_state) | `() -> i32` | Drain, and answer one of the `TIMESTAMP_*` codes. |
//! | [`__crcbl_web_gpu_probe_timestamp_ptr`](shim::__crcbl_web_gpu_probe_timestamp_ptr) | `() -> i32` | Where the two ticks start, as little-endian `u64`. |
//! | [`__crcbl_web_gpu_probe_timestamp_len`](shim::__crcbl_web_gpu_probe_timestamp_len) | `() -> i32` | How many bytes there are. **Zero is a failed read**, and two zero values are a pass nothing timed. |
//! | [`__crcbl_web_gpu_probe_clamp_supported`](shim::__crcbl_web_gpu_probe_clamp_supported) | `() -> i32` | Whether the opened device has the browser's `depth-clip-control`, as `1` or `0`. Read this before asking. |
//! | [`__crcbl_web_gpu_probe_clamp`](shim::__crcbl_web_gpu_probe_clamp) | `() -> i32` | Encode two passes that draw one triangle past the far plane through two pipelines differing only in `depth_clamp`, copy both targets out and ask for the bytes. |
//! | [`__crcbl_web_gpu_probe_clamp_poll`](shim::__crcbl_web_gpu_probe_clamp_poll) | `() -> i32` | Poll that readback once, and register the wait. |
//! | [`__crcbl_web_gpu_probe_clamp_state`](shim::__crcbl_web_gpu_probe_clamp_state) | `() -> i32` | Drain, and answer one of the `CLAMP_*` codes. |
//! | [`__crcbl_web_gpu_probe_clamp_reason_ptr`](shim::__crcbl_web_gpu_probe_clamp_reason_ptr) | `() -> i32` | Where the reason the depth-clamp readback stopped starts. Empty unless the state is [`CLAMP_FAILED`] or [`CLAMP_UNDECODABLE`]. |
//! | [`__crcbl_web_gpu_probe_clamp_reason_len`](shim::__crcbl_web_gpu_probe_clamp_reason_len) | `() -> i32` | How long it is, in UTF-8 bytes. |
//! | [`__crcbl_web_gpu_probe_clamp_bytes_ptr`](shim::__crcbl_web_gpu_probe_clamp_bytes_ptr) | `() -> i32` | Where the two targets' texels start — the clamped one's block first — once [`__crcbl_web_gpu_probe_clamp_state`](shim::__crcbl_web_gpu_probe_clamp_state) answers [`CLAMP_READY`]. |
//! | [`__crcbl_web_gpu_probe_clamp_bytes_len`](shim::__crcbl_web_gpu_probe_clamp_bytes_len) | `() -> i32` | How many bytes there are, or `0` if the depth-clamp probe has not answered. |
//! | [`__crcbl_web_gpu_probe_first_instance_supported`](shim::__crcbl_web_gpu_probe_first_instance_supported) | `() -> i32` | Whether the opened device has the browser's `indirect-first-instance`, as `1` or `0`. Read this before asking. |
//! | [`__crcbl_web_gpu_probe_first_instance`](shim::__crcbl_web_gpu_probe_first_instance) | `() -> i32` | Encode two passes that draw one half-width quad through one pipeline off two argument structures differing only in `firstInstance`, copy both targets out and ask for the bytes. |
//! | [`__crcbl_web_gpu_probe_first_instance_poll`](shim::__crcbl_web_gpu_probe_first_instance_poll) | `() -> i32` | Poll that readback once, and register the wait. |
//! | [`__crcbl_web_gpu_probe_first_instance_state`](shim::__crcbl_web_gpu_probe_first_instance_state) | `() -> i32` | Drain, and answer one of the `FIRST_INSTANCE_*` codes. |
//! | [`__crcbl_web_gpu_probe_first_instance_reason_ptr`](shim::__crcbl_web_gpu_probe_first_instance_reason_ptr) | `() -> i32` | Where the reason the first-instance readback stopped starts. Empty unless the state is [`FIRST_INSTANCE_FAILED`] or [`FIRST_INSTANCE_UNDECODABLE`]. |
//! | [`__crcbl_web_gpu_probe_first_instance_reason_len`](shim::__crcbl_web_gpu_probe_first_instance_reason_len) | `() -> i32` | How long it is, in UTF-8 bytes. |
//! | [`__crcbl_web_gpu_probe_first_instance_bytes_ptr`](shim::__crcbl_web_gpu_probe_first_instance_bytes_ptr) | `() -> i32` | Where the two targets' texels start — the zero draw's block first — once [`__crcbl_web_gpu_probe_first_instance_state`](shim::__crcbl_web_gpu_probe_first_instance_state) answers [`FIRST_INSTANCE_READY`]. |
//! | [`__crcbl_web_gpu_probe_first_instance_bytes_len`](shim::__crcbl_web_gpu_probe_first_instance_bytes_len) | `() -> i32` | How many bytes there are, or `0` if the first-instance probe has not answered. |
//! | [`__crcbl_web_gpu_probe_texture_sample`](shim::__crcbl_web_gpu_probe_texture_sample) | `() -> i32` | Encode one frame — a two-by-two `Rgba8Unorm` source uploaded with four different texels, a **nearest** sampler, a bind group holding that source's view and that sampler, and a pass drawing a fullscreen quad whose fragment shader samples it — then copy the target out and ask for the bytes. |
//! | [`__crcbl_web_gpu_probe_texture_sample_poll`](shim::__crcbl_web_gpu_probe_texture_sample_poll) | `() -> i32` | Poll that readback once, and register the wait. |
//! | [`__crcbl_web_gpu_probe_texture_sample_state`](shim::__crcbl_web_gpu_probe_texture_sample_state) | `() -> i32` | Drain, and answer one of the `TEXTURE_SAMPLE_*` codes. |
//! | [`__crcbl_web_gpu_probe_texture_sample_reason_ptr`](shim::__crcbl_web_gpu_probe_texture_sample_reason_ptr) | `() -> i32` | Where the reason the texture-sample readback stopped starts. Empty unless the state is [`TEXTURE_SAMPLE_FAILED`] or [`TEXTURE_SAMPLE_UNDECODABLE`]. |
//! | [`__crcbl_web_gpu_probe_texture_sample_reason_len`](shim::__crcbl_web_gpu_probe_texture_sample_reason_len) | `() -> i32` | How long it is, in UTF-8 bytes. |
//! | [`__crcbl_web_gpu_probe_texture_sample_bytes_ptr`](shim::__crcbl_web_gpu_probe_texture_sample_bytes_ptr) | `() -> i32` | Where the sampled target's texels start, once [`__crcbl_web_gpu_probe_texture_sample_state`](shim::__crcbl_web_gpu_probe_texture_sample_state) answers [`TEXTURE_SAMPLE_READY`]. |
//! | [`__crcbl_web_gpu_probe_texture_sample_bytes_len`](shim::__crcbl_web_gpu_probe_texture_sample_bytes_len) | `() -> i32` | How many bytes there are, or `0` if the texture-sampling probe has not answered. |
//! | [`__crcbl_web_gpu_probe_bc_sample_supported`](shim::__crcbl_web_gpu_probe_bc_sample_supported) | `() -> i32` | `1` if the **opened device** has `texture-compression-bc`. What tells a device that withheld the feature from a request that never happened. |
//! | [`__crcbl_web_gpu_probe_bc_sample`](shim::__crcbl_web_gpu_probe_bc_sample) | `() -> i32` | Encode one frame — a `Bc1RgbaUnorm` source two blocks square uploaded at a padded block pitch, group AJ's **nearest** sampler and shader, a bind group holding that compressed view and that sampler, and a pass drawing a fullscreen quad whose fragment shader samples it — then copy the target out and ask for the bytes. `0` if the device opened without the feature, which leaves the probe [`BC_SAMPLE_UNSUPPORTED`]. |
//! | [`__crcbl_web_gpu_probe_bc_sample_poll`](shim::__crcbl_web_gpu_probe_bc_sample_poll) | `() -> i32` | Poll that readback once, and register the wait. |
//! | [`__crcbl_web_gpu_probe_bc_sample_state`](shim::__crcbl_web_gpu_probe_bc_sample_state) | `() -> i32` | Drain, and answer one of the `BC_SAMPLE_*` codes. |
//! | [`__crcbl_web_gpu_probe_bc_sample_reason_ptr`](shim::__crcbl_web_gpu_probe_bc_sample_reason_ptr) | `() -> i32` | Where the reason the BC readback stopped starts. Empty unless the state is [`BC_SAMPLE_FAILED`] or [`BC_SAMPLE_UNDECODABLE`]. |
//! | [`__crcbl_web_gpu_probe_bc_sample_reason_len`](shim::__crcbl_web_gpu_probe_bc_sample_reason_len) | `() -> i32` | How long it is, in UTF-8 bytes. |
//! | [`__crcbl_web_gpu_probe_bc_sample_bytes_ptr`](shim::__crcbl_web_gpu_probe_bc_sample_bytes_ptr) | `() -> i32` | Where the decoded target's texels start, once [`__crcbl_web_gpu_probe_bc_sample_state`](shim::__crcbl_web_gpu_probe_bc_sample_state) answers [`BC_SAMPLE_READY`]. |
//! | [`__crcbl_web_gpu_probe_bc_sample_bytes_len`](shim::__crcbl_web_gpu_probe_bc_sample_bytes_len) | `() -> i32` | How many bytes there are, or `0` if the BC probe has not answered. |
//! | [`__crcbl_web_gpu_probe_pass_span_supported`](shim::__crcbl_web_gpu_probe_pass_span_supported) | `() -> i32` | Whether the opened device has the browser's `timestamp-query`, as `1` or `0`. [`__crcbl_web_gpu_probe_timestamp_supported`](shim::__crcbl_web_gpu_probe_timestamp_supported)'s answer, read for this probe's own set. |
//! | [`__crcbl_web_gpu_probe_pass_span`](shim::__crcbl_web_gpu_probe_pass_span) | `(i32) -> i32` | Encode [`PROBE_PASS_SPAN_SUBMITS`] submissions of [`PROBE_PASS_SPAN_PASSES`] empty compute passes and [`PROBE_PASS_SPAN_PASSES`] passes dispatching `workgroups` workgroups of [`PROBE_PASS_SPAN_WGSL`], every one timed through its own descriptor, and ask for every boundary. **`workgroups` is the caller's number**, the way [`__crcbl_web_gpu_probe_buffer`](shim::__crcbl_web_gpu_probe_buffer)'s size is. `1`, or `0` if no device has opened, the device has no `timestamp-query`, the probe is re-entered, or another channel is installed. |
//! | [`__crcbl_web_gpu_probe_pass_span_state`](shim::__crcbl_web_gpu_probe_pass_span_state) | `() -> i32` | Drain, and answer one of the `PASS_SPAN_*` codes. |
//! | [`__crcbl_web_gpu_probe_pass_span_ptr`](shim::__crcbl_web_gpu_probe_pass_span_ptr) | `() -> i32` | Where the boundaries start, as little-endian `u64` in [`probe_pass_span_query`]'s order. |
//! | [`__crcbl_web_gpu_probe_pass_span_len`](shim::__crcbl_web_gpu_probe_pass_span_len) | `() -> i32` | How many bytes there are. **Zero is a failed read**, not an empty success. |
//! | [`__crcbl_web_gpu_probe_parity`](shim::__crcbl_web_gpu_probe_parity) | `() -> i32` | Build a [`WebGpuDevice`] around the opened device's caps, walk its whole [`supports`](crcbl_hal::Device::supports) matrix and hold it against [`DIVERGENCES`](crcbl_hal::DIVERGENCES). One of the `PARITY_*` codes. Asks the browser nothing. |
//! | [`__crcbl_web_gpu_probe_parity_checked`](shim::__crcbl_web_gpu_probe_parity_checked) | `() -> i32` | How many capabilities that walked, or `0` if it has not run. |
//! | [`__crcbl_web_gpu_probe_parity_held`](shim::__crcbl_web_gpu_probe_parity_held) | `() -> i32` | How many of those were settled, rather than left unprovable by a device that withheld the gating feature. |
//! | [`__crcbl_web_gpu_probe_parity_report_ptr`](shim::__crcbl_web_gpu_probe_parity_report_ptr) | `() -> i32` | Where the matrix starts — one `Capability=verdict` token per capability. |
//! | [`__crcbl_web_gpu_probe_parity_report_len`](shim::__crcbl_web_gpu_probe_parity_report_len) | `() -> i32` | How long it is, in UTF-8 bytes. |
//! | [`__crcbl_web_gpu_probe_parity_failures_ptr`](shim::__crcbl_web_gpu_probe_parity_failures_ptr) | `() -> i32` | Where the disagreements start, one per line. Empty on [`PARITY_MATCHED`]. |
//! | [`__crcbl_web_gpu_probe_parity_failures_len`](shim::__crcbl_web_gpu_probe_parity_failures_len) | `() -> i32` | How long that text is, in UTF-8 bytes. |
//!
//! **The limit index order** the `limit_` readers take — the adapter's pair
//! and the device's alike — is
//! [`Limits`](crcbl_hal::Limits)' own field order, with
//! `max_compute_workgroup_size` spending three consecutive indices on X, Y and
//! Z. It is written out here because the JS side reads it back against this
//! table and nothing else states it:
//!
//! ```text
//!  0 max_image_2d                   10 max_draw_indirect_count
//!  1 max_image_3d                   11 max_compute_workgroup_size[0]
//!  2 max_image_array_layers         12 max_compute_workgroup_size[1]
//!  3 max_storage_buffer_range       13 max_compute_workgroup_size[2]
//!  4 max_uniform_buffer_range       14 max_compute_invocations_per_workgroup
//!  5 max_bind_groups                15 max_compute_workgroups_per_dimension
//!  6 max_bindless_descriptors       16 min_uniform_buffer_offset_alignment
//!  7 max_push_constant_size         17 min_storage_buffer_offset_alignment
//!  8 max_color_attachments          18 optimal_buffer_copy_offset_alignment
//!  9 max_sample_count               19 max_sampler_anisotropy, as f32::to_bits
//! ```
//!
//! Every row but the last is an unsigned integer widened to 64 bits. The last
//! is an `f32` carried as its bit pattern, because this ABI has no float in it
//! — a reader that rounded it instead would report `1.5` and `1.0` as the same
//! ceiling.
//!
//! **`state` before `ptr`, always** — the log queue's rule and for its reason:
//! a `state` call decodes a buffer and clones a string out of it, so it
//! allocates, and an allocation may grow wasm memory and detach a `Uint8Array`
//! built before the call. The pointers, the lengths and the numbers allocate
//! nothing.
//!
//! **Any one `state` drains for all three probes.** There is one channel and one
//! committed reply buffer, so the first of the three calls in a frame decodes it
//! and hands each probe its own answer; the others find nothing left and report
//! what their probe now holds. The consequence worth stating: a buffer that will
//! not decode is reported by whichever was asked first, as that probe's
//! `*_UNDECODABLE`, and the others report the state they were already in.
//! Dropping the other probes' answers instead would leave a command waiting for
//! ever, which is the one thing this channel must never do.
//!
//! # The device this asks for, and why it asks for so little
//!
//! [`probe_device_desc`] requires [`Features::COMPUTE`](crcbl_hal::Features::COMPUTE)
//! — core WebGPU, so every browser can satisfy it — and asks for **nothing
//! optional it cannot then observe**. The parsimony is not timidity: it is what
//! makes the answer checkable. A device opened with nearly nothing is one the
//! page can open a second time for itself and compare against, and its
//! capabilities differ from the *adapter's* on any machine whose adapter reports
//! more than what was asked for. A request that asked for everything the adapter
//! had would produce a device whose capabilities equal the adapter's, and a
//! backend that reported the adapter's record for its device would then pass.
//!
//! **The exceptions are the features whose capability has no witness without
//! them**, and there is one test for admitting a feature to this list: the
//! backend declares a capability, and the only way to see that capability
//! *happen* is a device that enabled the gate. A feature admitted for any other
//! reason spends the distinction above and buys nothing.
//!
//! [`TIMESTAMP_QUERY`](crcbl_hal::Features::TIMESTAMP_QUERY) is the first. A
//! `GPUQuerySet` of type `'timestamp'` needs the browser's `timestamp-query`, so
//! a device that did not ask could not create one and groups AF and AL would
//! have no claim to hold. What the device buys group AL is the *separation* it
//! reads back: passes that dispatch a loop span more of the browser's own clock
//! than the empty passes beside them in the same frame, and no device that
//! withheld the gate can show that.
//!
//! [`DEPTH_CLAMP`](crcbl_hal::Features::DEPTH_CLAMP) is the second, on the same
//! test and for a sharper reason: this crate *reports* it to callers off the
//! browser's `depth-clip-control`, and
//! [`depth_clamp`](crcbl_hal::PrimitiveState::depth_clamp) is refused on a
//! device that did not enable it — so before group AH there was no pipeline
//! anywhere with the flag set that a browser had ever seen, and the capability
//! was reported on the strength of a node stub recording a descriptor. What the
//! device buys is the *difference* group AH reads back: geometry past the far
//! plane rasterises through the clamped pipeline and is clipped away by the one
//! beside it, and no device that withheld the gate can show that.
//!
//! [`INDIRECT_FIRST_INSTANCE`](crcbl_hal::Features::INDIRECT_FIRST_INSTANCE) is
//! the third, on the same test again: this crate reports it off the browser's
//! `indirect-first-instance`, core WebGPU accepts only a zero `firstInstance` in
//! an indirect draw's argument structure, and until group AI nothing had ever
//! put another number in one — [`PROBE_INDIRECT_ARGS_BYTES`] zeroes the field in
//! every structure it holds, because on a device without the gate it must. What
//! the device buys is the *difference* group AI reads back: the same quad,
//! drawn twice off structures that differ only in that field, lands on opposite
//! halves of its target, and no device that withheld the gate can show that.
//!
//! [`TEXTURE_COMPRESSION_BC`](crcbl_hal::Features::TEXTURE_COMPRESSION_BC) is
//! the last, on the same test once more: this crate reports it off the browser's
//! `texture-compression-bc`, [`Format`] spells nine BC
//! formats, and WebGPU refuses to *create* a texture in any of them on a device
//! that did not enable the feature — so before group AK no compressed texture
//! had ever existed in a browser here, and the capability rested on a node stub
//! recording the descriptor it was handed. What the device buys is the picture
//! group AK reads back: a source no CPU in this repository can decode, sampled
//! through group AJ's own shader, coming back as the four endpoints its blocks
//! spell.
//!
//! Each is *optional* rather than required, so a browser without any of them
//! still opens a device and the probe reports [`TIMESTAMP_UNSUPPORTED`],
//! [`PASS_SPAN_UNSUPPORTED`], [`CLAMP_UNSUPPORTED`],
//! [`FIRST_INSTANCE_UNSUPPORTED`] or [`BC_SAMPLE_UNSUPPORTED`] with a reason
//! rather than failing to start.
//! `web/tools/probe-groups.mjs` opens its reference device with the same
//! request, so the two are compared like for like.
//!
//! [`DeviceDesc::for_adapter`](crcbl_hal::DeviceDesc::for_adapter) is
//! deliberately *not* what this uses: it requires
//! [`TIMELINE_SEMAPHORE`](crcbl_hal::Features::TIMELINE_SEMAPHORE), which WebGPU
//! does not have, so it is the refusal case rather than the opening one. See
//! [`crate::device`].
//!
//! # `CreateSurface` is one export, and that is the command's shape
//!
//! [`__crcbl_web_gpu_probe_surface`](shim::__crcbl_web_gpu_probe_surface) has no
//! `state`, no codes of its own and nothing to absorb, because
//! [`CreateSurface`](crate::Command::CreateSurface) has **no entry on the reply
//! channel**: identity is positional, so wasm names the handle itself and moves
//! on, and there is nothing for a browser to send back. A state machine here
//! would have one state and a poll would have nothing to poll for, so the honest
//! shape is one call that encodes one command and answers whether it went.
//!
//! [`__crcbl_web_gpu_probe_buffer`](shim::__crcbl_web_gpu_probe_buffer) has the
//! same shape for the same reason — [`CreateBuffer`](crate::Command::CreateBuffer)
//! is answered by nothing either — with one difference that is the command's
//! rather than this module's: **it is a device method, so it refuses until a
//! device has opened.** That is [`__crcbl_web_gpu_probe_device`](shim::__crcbl_web_gpu_probe_device)'s
//! ordering rule seen once further along, and it is a rule about what the
//! *replayer* has rather than about what the descriptor names: nothing in a
//! [`BufferDesc`] comes from the device, but the
//! `createBuffer` call needs one, and a stream that asks before then is asking
//! the page for something it has not got. `web/engine/gpu-replay.js` records
//! exactly that as a `take_error`, which is where a buffer failure goes for
//! want of a reply channel.
//!
//! # The image pair is that shape twice, and the second one names the first
//!
//! [`__crcbl_web_gpu_probe_image`](shim::__crcbl_web_gpu_probe_image) is
//! [`__crcbl_web_gpu_probe_buffer`](shim::__crcbl_web_gpu_probe_buffer) in every
//! respect — a device method, so it refuses until a device has opened; no
//! `state`, because nothing answers a creation; the numbers passed in by the
//! page, so what it reads back off `GPUTexture` is something it chose.
//!
//! [`__crcbl_web_gpu_probe_image_view`](shim::__crcbl_web_gpu_probe_image_view)
//! is the one export here whose command **depends on another command having
//! worked**, and it cannot check that: the image lives in the page's replayer
//! and nothing in wasm holds one. So it refuses on the same condition its
//! neighbour does — no device — and an image handle that resolves to nothing is
//! the replayer's to report, through `Device::take_error`, exactly as a buffer
//! that could not be made is. That is a decision `web/engine/gpu-replay.js`
//! argues rather than an omission here: a view naming a missing image is a far
//! side that got its ordering wrong mid-frame, and taking the frame down over it
//! would abandon every command after it.
//!
//! The pair is also what puts [`ImageSubresourceRange::ALL`](crcbl_hal::ImageSubresourceRange::ALL)
//! in front of a real browser. Both counts in
//! [`PROBE_IMAGE_VIEW_DESC`] are the sentinel, they cross verbatim by the rule
//! `docs/browser.md` sets, and WebGPU spells "the rest" as an
//! **absent** descriptor member rather than as a number — so a replayer that
//! passed `4294967295` on builds a view the browser refuses, and only a browser
//! can say so.
//!
//! # The sampler is the same shape a third time, and it reports almost nothing
//!
//! [`__crcbl_web_gpu_probe_sampler`](shim::__crcbl_web_gpu_probe_sampler) is
//! [`__crcbl_web_gpu_probe_image_view`](shim::__crcbl_web_gpu_probe_image_view)
//! in every structural respect — a device method, so it refuses until a device
//! has opened; no `state`, because nothing answers a creation; no arguments,
//! because the descriptor is fixed.
//!
//! **What differs is what a browser can be asked about it, and the answer is:
//! its label.** A `GPUSampler` has no other readable member at all — no filters,
//! no address modes, no clamps — so the "pass the numbers in, read them back
//! off the object" argument the image and buffer probes are built on has nothing
//! to work with here. What is left is exactly what a stub cannot fake: that the
//! object is an instance of this browser's own `GPUSampler`, and that the device
//! reported nothing about the descriptor afterwards.
//!
//! That second half is what makes [`PROBE_SAMPLER_DESC`] worth choosing rather
//! than defaulting. Its `lod_max` is [`f32::MAX`] — the "no limit" sentinel
//! [`SamplerDesc::default`] carries — which crosses the wire verbatim by the
//! same rule the view's range does, and which the replayer has to hand WebGPU as
//! an explicit `lodMaxClamp` rather than by omitting the member: WebGPU's own
//! default for that member is a *number* rather than "the rest", so an omission
//! silently substitutes it. Only a browser can say the value this seam sends is
//! one `createSampler` accepts, and it says so by reporting nothing on the
//! device's error channel.
//!
//! # The bind-group layout is that shape a fourth time, and it is a *list*
//!
//! [`__crcbl_web_gpu_probe_bind_group_layout`](shim::__crcbl_web_gpu_probe_bind_group_layout)
//! is [`__crcbl_web_gpu_probe_sampler`](shim::__crcbl_web_gpu_probe_sampler) in
//! every structural respect, down to what a browser can be asked about the
//! result: **a `GPUBindGroupLayout` reports its `label` and nothing else**, so
//! the evidence is again the object's class and the device's silence afterwards.
//!
//! What is new is the *body*. Every command before this one is a fixed set of
//! fields; this one is a counted list of structs, and each struct carries an
//! enum whose variants have different-length payloads. A stride wrong by a byte
//! therefore does not truncate — it decodes the next entry out of the middle of
//! this one, and produces a layout that is well-formed and describes different
//! resources. [`PROBE_BIND_GROUP_LAYOUT_ENTRIES`] is four entries for that
//! reason, and every one of them is a kind WebGPU can express, so what a browser
//! is being asked is whether the *whole list* survived.
//!
//! Its neighbour [`__crcbl_web_gpu_probe_surface_caps`](shim::__crcbl_web_gpu_probe_surface_caps)
//! is the opposite case and has the full awaited shape, because
//! [`SurfaceCaps`](crate::Command::SurfaceCaps) **is** answered — with the
//! capabilities or with a refusal, and both name the sequence it was assigned.
//!
//! That also decides where a failure surfaces. A canvas id the page has not
//! registered, or a canvas that will not give up a `webgpu` context, is a
//! `SurfaceError` **thrown out of the replayer in JS** — the far side cannot be
//! told, so the near side is. `web/engine/gpu-replay.js` argues that choice
//! where it is made.
//!
//! # Why three numbers and not the whole of `AdapterInfo`
//!
//! These exist for the browser gate, and a gate check is only worth its line if a
//! browser can **corroborate** it — the adapter-name check compares what wasm
//! received against what `navigator.gpu` tells the same page, which is what makes
//! it evidence rather than a constant. Two of the seven fields on the wire have
//! that property: the feature set, which the page can rebuild from
//! `adapter.features`, and the limits, which the page can read off
//! `adapter.limits`. Both vary per machine and per browser.
//!
//! The other five do not. `vendor_id`, `device_id`, `device_type` and `driver`
//! are the documented absences — a browser has nothing to disagree with — and
//! `id` is `0` by construction. Exporting them would add checks that can only
//! restate a constant, so they are held by `cargo test` and by
//! `web/tools/gpu-replay.mjs` instead, where the whole record is compared field
//! for field.
//!
//! `max_image_2d` is one limit of nineteen for the same reason: it is
//! `maxTextureDimension2D`, which differs between a phone and a desktop, so it
//! catches a limits block that crossed as zeros. What holds the other eighteen is
//! the mapping check the gate runs in-page against the live adapter, plus the
//! committed fixture.
//!
//! The device's three numbers are the same three for the same reasons, and one
//! more: **they are what says the device's capabilities are not a copy of the
//! adapter's.** A page can open a device with the descriptor the replayer uses
//! and read `device.features` and `device.limits.maxTextureDimension2D` off it,
//! which is what the gate holds wasm's numbers to.
//!
//! It is the *features* that carry that distinction now, not the limits. The
//! replayer asks `requestDevice` for every limit the adapter reports — WebGPU's
//! default of eight storage buffers per shader stage is below what
//! `crcbl-render` binds — so a device's limits equal its adapter's by
//! construction, while an optional feature the request did not name is still not
//! granted. A backend that copied the adapter's record would therefore still be
//! visible, and in the one place it can be.
//!
//! `i32` pairs rather than one `i64` because the whole of this ABI is
//! `(i32, …) -> i32`, which `docs/browser.md` sets as the
//! convention and which needs no `BigInt` on the JS side.
//!
//! # Why the preferred format, and not the whole of `SurfaceCaps`
//!
//! The same argument, landing on exactly one field. [`SurfaceCaps`](crcbl_hal::SurfaceCaps) has six, and
//! five of them are **this seam's decisions rather than the browser's**:
//! `web/engine/gpu-replay.js` fills [`present_modes`](crcbl_hal::SurfaceCaps::present_modes)
//! with `Fifo` alone because WebGPU has no present mode at all,
//! [`composite_alpha`](crcbl_hal::SurfaceCaps::composite_alpha) with the two
//! `GPUCanvasConfiguration.alphaMode` spellings, the two image counts with the
//! statement that a canvas has one configuration, and
//! [`current_extent`](crcbl_hal::SurfaceCaps::current_extent) with nothing. A browser has
//! no opinion to disagree with about any of them, so an export for each would
//! buy checks that can only read back what that file wrote.
//!
//! [`formats`](crcbl_hal::SurfaceCaps::formats) is the field the browser fills, and what
//! [`preferred_format`](crcbl_hal::SurfaceCaps::preferred_format) answers off it is the
//! **sRGB counterpart of `getPreferredCanvasFormat()`** — that call is what
//! `web/engine/gpu-replay.js` leads the list with, and `preferred_format` takes
//! the first sRGB entry. **That varies by browser and by machine and the page can
//! ask for it independently**, so it is the one value here a gate check can
//! corroborate instead of restate, and it is exported as its wire code. The
//! counterpart is not a format a canvas can be *configured* with — no `-srgb` one
//! is — so what the gate corroborates is the pairing, which is exactly the step
//! that was missing while the deployed site presented every frame a transfer
//! function too dark.
//!
//! Two of the other five are exported anyway, doing a different job. The format
//! is one code out of a record of three lists, two counts and an optional pair,
//! and it decodes correctly whatever happens to the rest — so
//! [`present_modes`](crcbl_hal::SurfaceCaps::present_modes), which the seam promises always
//! contains [`Fifo`](crcbl_hal::PresentMode::Fifo), and the presence of
//! [`current_extent`](crcbl_hal::SurfaceCaps::current_extent), which a browser never has, are
//! the two cheapest facts that say the rest of the record survived the crossing:
//! an empty mode list or an extent that appeared from nowhere is a reader that
//! lost its place after the first list. Neither is a count written into a check,
//! which would only assert what the replayer chose; both are invariants that hold
//! however many entries there turn out to be.
//!
//! # The capability query takes nothing, so there is one answer to observe
//!
//! Its neighbours take what they can: the enumeration takes nothing, and the
//! device request takes its adapter from the enumeration that was answered and
//! refuses to encode until there is one. This one takes nothing either, because
//! [`Command::SurfaceCaps`](crate::Command::SurfaceCaps) carries nothing —
//! `getPreferredCanvasFormat()` is a method on `GPU` and the rest of the record
//! is fixed for a canvas, so the surface and the adapter the HAL call names are
//! validated by an `impl Instance` against its own tables and never travel.
//!
//! What that costs is the refusals: a stale surface handle and an adapter index
//! nothing enumerated were the two causes this export could drive, and neither
//! is a question the wire asks any more. The only cause left is
//! [`Backend`](crate::SurfaceCapsFailure::Backend), which is the replayer meeting
//! something it did not anticipate — a canvas format this seam has no
//! [`Format`] for — and which nothing here can provoke on
//! demand. So what a browser gate can observe of this command is the *answer*,
//! and [`CAPS_REFUSED`] is a path `cargo test` drives rather than a browser.
//!
//! `web/engine/gpu-probe.js` is the page's half, and
//! `web/tools/browser-e2e.mjs` is what drives it in a real browser.

use core::fmt::Write as _;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use crcbl_core::Handle;
use crcbl_hal::{
    BindGroupDesc, BindGroupEntry, BindGroupHandle, BindGroupLayoutDesc, BindGroupLayoutEntry,
    BindGroupLayoutHandle, BindingFlags, BindingKind, BindingResource, BufferDesc, BufferHandle,
    BufferImageCopy, BufferUsage, Capability, ClearValue, ColorAttachment, ColorTargetState,
    ColorWrites, CommandBufferHandle, CommandEncoderDesc, CullMode, Device, Extent3d, Features,
    FilterMode, Format, FrontFace, GraphicsPipelineDesc, GraphicsPipelineHandle, ImageAspect,
    ImageDesc, ImageHandle, ImageSubresourceLayers, ImageSubresourceRange, ImageType, ImageUsage,
    ImageViewDesc, ImageViewHandle, ImageViewType, IndexFormat, LoadOp, MemoryLocation,
    MultisampleState, Offset3d, ParityVerdict, PipelineLayoutDesc, PipelineLayoutHandle,
    PolygonMode, PrimitiveState, PrimitiveTopology, QueueHandle, ReadbackDesc, ReadbackHandle,
    Rect2d, RenderPassDesc, SampleType, SamplerAddressMode, SamplerDesc, SamplerHandle,
    ShaderEntry, ShaderModuleDesc, ShaderModuleHandle, ShaderStages, StoreOp, SubmitInfo,
    divergence, parity_verdict,
};

use self::occlusion::OcclusionValuesProbe;
use self::pass_span::PassSpanProbe;
use self::timestamp::TimestampProbe;
use crate::device::DeviceProbe;
use crate::hal::instance::SurfaceTable;
use crate::hal::{HandlePool, SharedChannel, WebGpuDevice};
use crate::instance::{AdapterProbe, SurfaceCapsProbe};
use crate::reply::Reply;
use crate::web::{StreamChannel, install};

mod adapter;
mod clamp;
mod copy_chain;
mod depth;
mod device;
mod dispatch;
mod dispatch_indirect;
mod draw;
mod fill;
mod indirect_draw;
mod limits;
mod msaa;
mod occlusion;
mod pass_span;
mod pipelines;
mod present;
mod readback;
mod reconfigure;
mod resources;
mod stencil;
mod surface_caps;
mod timestamp;

pub use adapter::*;
pub use clamp::*;
pub use copy_chain::*;
pub use depth::*;
pub use device::*;
pub use dispatch::*;
pub use dispatch_indirect::*;
pub use draw::*;
pub use fill::*;
pub use indirect_draw::*;
pub use msaa::*;
pub use occlusion::*;
pub use pass_span::*;
pub use pipelines::*;
pub use present::*;
pub use readback::*;
pub use reconfigure::*;
pub use resources::*;
pub use stencil::*;
pub use surface_caps::*;
pub use timestamp::*;

/// Nothing has been asked, or there is no channel to ask through.
pub const FIRST_INSTANCE_UNASKED: u32 = 0;
/// The setup frame — two colour targets of the same size, one pipeline, the
/// args and index buffers filled, a pass into each target that clears to
/// [`PROBE_FIRST_INSTANCE_CLEAR_BYTES`] and records one
/// `draw_indexed_indirect` off [`PROBE_FIRST_INSTANCE_ARGS_BYTES`], the two
/// copies into one buffer, the submit and the request — is on the stream, and
/// no poll has been issued.
pub const FIRST_INSTANCE_REQUESTED: u32 = 1;
/// A [`poll_readback`](crate::StreamWriter::poll_readback) is out and its reply
/// has not arrived.
pub const FIRST_INSTANCE_WAITING: u32 = 2;
/// The last poll was answered [`Pending`](crcbl_hal::ReadbackState::Pending):
/// the map has not resolved yet, so the next frame polls again.
pub const FIRST_INSTANCE_PENDING: u32 = 3;
/// The bytes are in. [`shim::__crcbl_web_gpu_probe_first_instance_bytes_ptr`]
/// and [`shim::__crcbl_web_gpu_probe_first_instance_bytes_len`] carry them — the
/// zero draw's target followed by the one draw's, and the `firstInstance`
/// reached the GPU exactly when the first block's left half is
/// [`PROBE_FIRST_INSTANCE_DRAW_BYTES`] and the second block's right half is.
pub const FIRST_INSTANCE_READY: u32 = 4;
/// The committed reply buffer would not decode, or answered a command nobody
/// asked; the reason is the [`DecodeError`](crate::DecodeError).
/// [`CLAMP_UNDECODABLE`]'s twin.
pub const FIRST_INSTANCE_UNDECODABLE: u32 = 5;
/// The **device** opened without [`Features::INDIRECT_FIRST_INSTANCE`], so
/// nothing was encoded: core WebGPU accepts only a zero `firstInstance` in an
/// indirect draw, and a frame that quietly wrote zero into both structures
/// instead would read back two identical halves and prove nothing.
/// [`CLAMP_UNSUPPORTED`]'s shape, and
/// [`shim::__crcbl_web_gpu_probe_first_instance_supported`] is what the device
/// reported.
pub const FIRST_INSTANCE_UNSUPPORTED: u32 = 6;
/// The browser refused the first-instance readback and said why: a
/// [`Reply::ReadbackFailed`] named this probe's poll. The reason is the
/// browser's own words, carried by
/// [`shim::__crcbl_web_gpu_probe_first_instance_reason_ptr`] and
/// [`shim::__crcbl_web_gpu_probe_first_instance_reason_len`].
///
/// **A settled code, not a step**, [`CLAMP_FAILED`]'s reasoning: a readback is
/// answered exactly once, so nothing further is coming.
pub const FIRST_INSTANCE_FAILED: u32 = 7;

/// Nothing has been asked, or there is no channel to ask through.
pub const TEXTURE_SAMPLE_UNASKED: u32 = 0;
/// The setup frame — a two-by-two source image and a
/// [`PROBE_TEXTURE_SAMPLE_SIZE`] target, the upload buffer filled and copied
/// into the source, a nearest sampler, a bind group holding the source's view
/// and that sampler, one pipeline, a pass that clears to
/// [`PROBE_TEXTURE_SAMPLE_CLEAR_BYTES`] and draws a quad sampling the source,
/// the copy out, the submit and the request — is on the stream, and no poll has
/// been issued.
pub const TEXTURE_SAMPLE_REQUESTED: u32 = 1;
/// A [`poll_readback`](crate::StreamWriter::poll_readback) is out and its reply
/// has not arrived.
pub const TEXTURE_SAMPLE_WAITING: u32 = 2;
/// The last poll was answered [`Pending`](crcbl_hal::ReadbackState::Pending):
/// the map has not resolved yet, so the next frame polls again.
pub const TEXTURE_SAMPLE_PENDING: u32 = 3;
/// The bytes are in. [`shim::__crcbl_web_gpu_probe_texture_sample_bytes_ptr`]
/// and [`shim::__crcbl_web_gpu_probe_texture_sample_bytes_len`] carry them — one
/// block of `Rgba8Unorm` texels, and the texture reached the fragment shader
/// exactly when each quadrant of it is the source texel in the same corner.
pub const TEXTURE_SAMPLE_READY: u32 = 4;
/// The committed reply buffer would not decode, or answered a command nobody
/// asked; the reason is the [`DecodeError`](crate::DecodeError).
/// [`DRAW_UNDECODABLE`]'s twin.
pub const TEXTURE_SAMPLE_UNDECODABLE: u32 = 5;
/// The browser refused the texture-sample readback and said why: a
/// [`Reply::ReadbackFailed`] named this probe's poll. The reason is the
/// browser's own words, carried by
/// [`shim::__crcbl_web_gpu_probe_texture_sample_reason_ptr`] and
/// [`shim::__crcbl_web_gpu_probe_texture_sample_reason_len`].
///
/// **A settled code, not a step**, [`CLAMP_FAILED`]'s reasoning: a readback is
/// answered exactly once, so nothing further is coming.
///
/// **`6`, and there is no `7`.** The depth-clamp and first-instance probes spend
/// `6` on an `UNSUPPORTED` because a device can withhold the feature their
/// fixtures need; sampling a texture is core WebGPU and no device can withhold
/// it, so this probe's codes are [`DRAW_FAILED`]'s seven rather than those eight.
/// An arm nothing can reach would read as covered and cover nothing.
pub const TEXTURE_SAMPLE_FAILED: u32 = 6;

/// Nothing has been asked, or there is no channel to ask through.
pub const BC_SAMPLE_UNASKED: u32 = 0;
/// The setup frame — a [`PROBE_BC_SAMPLE_SOURCE_SIZE`]-square
/// [`Format::Bc1RgbaUnorm`] source and a
/// [`PROBE_TEXTURE_SAMPLE_SIZE`] target, the upload buffer filled with
/// [`PROBE_BC_SAMPLE_UPLOAD_BYTES`] and copied into the source, the sampler
/// group AJ samples through, a bind group holding the source's view and that
/// sampler, one pipeline, a pass that clears to
/// [`PROBE_TEXTURE_SAMPLE_CLEAR_BYTES`] and draws a quad sampling the source,
/// the copy out, the submit and the request — is on the stream, and no poll has
/// been issued.
pub const BC_SAMPLE_REQUESTED: u32 = 1;
/// A [`poll_readback`](crate::StreamWriter::poll_readback) is out and its reply
/// has not arrived.
pub const BC_SAMPLE_WAITING: u32 = 2;
/// The last poll was answered [`Pending`](crcbl_hal::ReadbackState::Pending):
/// the map has not resolved yet, so the next frame polls again.
pub const BC_SAMPLE_PENDING: u32 = 3;
/// The bytes are in. [`shim::__crcbl_web_gpu_probe_bc_sample_bytes_ptr`] and
/// [`shim::__crcbl_web_gpu_probe_bc_sample_bytes_len`] carry them — one block of
/// `Rgba8Unorm` texels, and the GPU decoded the compressed source exactly when
/// each quadrant of it is the `color0` of the BC1 block in the same corner.
pub const BC_SAMPLE_READY: u32 = 4;
/// The committed reply buffer would not decode, or answered a command nobody
/// asked; the reason is the [`DecodeError`](crate::DecodeError).
/// [`TEXTURE_SAMPLE_UNDECODABLE`]'s twin.
pub const BC_SAMPLE_UNDECODABLE: u32 = 5;
/// The **device** opened without
/// [`Features::TEXTURE_COMPRESSION_BC`](crcbl_hal::Features::TEXTURE_COMPRESSION_BC),
/// so nothing was encoded: WebGPU refuses a `bc1-rgba-unorm` texture on such a
/// device outright, and a frame that quietly uploaded the same colours through
/// an *uncompressed* source instead would read back four correct quadrants and
/// prove only what group AJ already proves.
/// [`FIRST_INSTANCE_UNSUPPORTED`]'s shape, and
/// [`shim::__crcbl_web_gpu_probe_bc_sample_supported`] is what the device
/// reported.
///
/// **This is the arm CI's Linux runner takes**, so it is the one that must not
/// read as covered on its own: the browser gate holds it to the browser's own
/// refusal of a BC1 texture rather than to nothing at all.
pub const BC_SAMPLE_UNSUPPORTED: u32 = 6;
/// The browser refused the BC readback and said why: a
/// [`Reply::ReadbackFailed`] named this probe's poll. The reason is the
/// browser's own words, carried by
/// [`shim::__crcbl_web_gpu_probe_bc_sample_reason_ptr`] and
/// [`shim::__crcbl_web_gpu_probe_bc_sample_reason_len`].
///
/// **A settled code, not a step**, [`CLAMP_FAILED`]'s reasoning: a readback is
/// answered exactly once, so nothing further is coming.
pub const BC_SAMPLE_FAILED: u32 = 7;

/// Nothing has run the report, or there is no channel to have opened a device
/// through.
pub const PARITY_UNASKED: u32 = 0;
/// No device has opened yet, so there is no [`DeviceCaps`](crcbl_hal::DeviceCaps)
/// to build a [`WebGpuDevice`] around and nothing to
/// report. An ordering rule rather than a failure — wait for
/// [`DEVICE_OPENED`].
pub const PARITY_NO_DEVICE: u32 = 1;
/// Every capability's declaration agrees with
/// [`DIVERGENCES`](crcbl_hal::DIVERGENCES).
pub const PARITY_MATCHED: u32 = 2;
/// At least one declaration disagrees with it, in one direction or the other.
/// [`shim::__crcbl_web_gpu_probe_parity_failures_ptr`] carries which, one per
/// line.
pub const PARITY_MISMATCHED: u32 = 3;

/// Build a fixed probe handle from its packed `(generation << 32) | index`
/// bits.
///
/// Generation `0` is invalid on [`Handle`]; every caller here packs a non-zero
/// generation in the high half, so the `None` arm is a compile-time guard
/// against a malformed constant.
const fn probe_handle<T>(bits: u64) -> Handle<T> {
    match Handle::from_bits(bits) {
        Some(handle) => handle,
        None => panic!("probe handle generation must not be zero"),
    }
}

/// One 8-bit channel as the `f32` a clear colour and a WGSL literal carry it as.
///
/// The probe's three colours are chosen as `Rgba8Unorm` *bytes* — that is what
/// the readback compares — and this is the one place they become floats, so the
/// clear the pass loads with and the bytes the gate asserts cannot drift apart.
const fn unorm8(byte: u8) -> f32 {
    byte as f32 / 255.0
}

// The draw probe (group T): the readback probe's frame with a real pipeline
// bound and a triangle drawn between the clear and the copy, so the pixels read
// back are the fragment's colour rather than the clear's. Every handle it names
// is `2 << 32` — a generation past every other probe's `1 << 32` — so its nine
// live resources never land in another probe's slot in the shared page, the way
// the readback and graphics-pipeline probes each reuse `1 << 32` across their own.

// The dispatch probe (group U): a compute shader that writes a known 32-bit
// pattern into a storage buffer, copied to a host buffer and read back, so the
// bytes prove a `dispatchWorkgroups` actually ran. Every handle it names is
// `3 << 32` — a generation past the draw probe's `2 << 32` and the readback
// probe's `1 << 32` — so its live resources never land in another probe's slot
// in the shared page. It creates *two* buffers, which the one type that carries
// two here (storage and host) distinguishes by index; every other resource is a
// different type, so a shared `3 << 32` is distinct by kind.
//
// **Named `PROBE_DISPATCH_*`, not `PROBE_COMPUTE_*`.** The compute-*pipeline*
// probe (group Q) already owns the `PROBE_COMPUTE_PIPELINE*` names for the
// pipeline it builds without ever dispatching; this probe is that one's draw-probe
// analogue — its own pipeline and its own frame that runs the dispatch — so it
// takes a distinct prefix the way [`PROBE_DRAW_PIPELINE`] is distinct from
// [`PROBE_GRAPHICS_PIPELINE`].

// The copy-chain probe (group V): a compute dispatch fills a storage buffer with
// a red `rgba8` pattern, that buffer is copied INTO a texture
// (`copy_buffer_to_image`), that texture is copied to a SECOND texture
// (`copy_image_to_image`), and the second is copied back OUT to a host buffer
// (`copy_image_to_buffer`) that is read back. The read-back texels are red only
// if both new copies ran, so one chain observes them both. Every handle is
// `4 << 32` — a generation past the dispatch probe's `3 << 32` — so its live
// resources never land in another probe's slot in the shared page; the handle
// kinds it shares with the fill probe (which is also `4 << 32`) are given
// distinct indices below.

// The fill probe (group W): a compute dispatch fills a 256-byte storage buffer
// with a pattern, `clear_buffer(offset 0, size 128)` zeroes its first
// half, and the whole buffer is copied to a host buffer and read back. The read
// back proves `clearBuffer` zeroed exactly its sub-range — the first half zero,
// the second half still the pattern. `4 << 32`, with the handle kinds it shares
// with the copy chain given distinct indices.

// The present probe (group X): the first probe to drive a *real canvas context*.
// It creates a surface on the page's canvas, configures an **sRGB** swapchain on
// it, acquires the frame, clears that acquired image, copies it out to a host
// buffer and reads it back — so the bytes prove the whole canvas-context path
// (configure, getCurrentTexture, render, copy) ran, AND that the frame was sRGB
// encoded on the way. Every handle it names is `5 << 32` — a generation past the
// copy-chain and fill probes' `4 << 32` — so its live resources never land in
// another probe's slot in the shared page.

// The reconfigure probe (group Y): the present probe's frame with one command
// more — the swapchain is created `Rgba8Unorm`, then RECONFIGURED `Bgra8Unorm`
// before the acquire. The bytes read back prove the reconfigure re-ran
// `configure`: a swapchain left `Rgba8Unorm` reads red back as `[255, 0, 0, 255]`,
// while one actually reconfigured to `Bgra8Unorm` reads the same red back in BGRA
// byte order, `[0, 0, 255, 255]`. Every handle it names is `6 << 32` — a
// generation past the present probe's `5 << 32` — so the two never collide in the
// shared page and can both run.

// The indirect-draw probe (group Z): the draw probe's frame with the draw made
// INDIRECT. Instead of `draw(0..3, 0..1)` it fills an indirect-args buffer and an
// index buffer with `write_buffer`, binds the index buffer, and records a
// `draw_indexed_indirect` — the live 3D-forward geometry path
// (`GeometryPath::IndirectPerBatch`). The pixels read back are still the
// fragment's red, so a read-back of the draw colour proves the indirect draw put
// exactly what the direct draw would. Every handle it names is `7 << 32` — a
// generation past the reconfigure probe's `6 << 32` — so its live resources never
// land in another probe's slot in the shared page. It creates *three* buffers
// (host readback, indirect args, index), which the one type that carries several
// here distinguishes by index; every other resource is a different type, so a
// shared `7 << 32` is distinct by kind.

// The indirect-dispatch probe (group AG): the dispatch probe's frame with the
// workgroup counts moved OFF the command and INTO a buffer. Instead of
// `dispatch(1, 1, 1)` it fills an indirect-args buffer with `write_buffer` and
// records a `dispatch_indirect` reading it, so what comes back says which
// counts the browser actually used rather than only that something ran. Every
// handle it names is `13 << 32` — a generation past the timestamp probe's
// `12 << 32` — so its live resources never land in another probe's slot in the
// shared page. It creates *three* buffers (storage, host readback, indirect
// args), which the one type that carries several here distinguishes by index;
// every other resource is a different type, so a shared `13 << 32` is distinct
// by kind.
//
// **Named `PROBE_DISPATCH_INDIRECT_*`.** `PROBE_INDIRECT_*` is the indirect
// *draw* probe (group Z), which is the graphics half of the same idea; this is
// the compute half and takes the prefix that says so.

// The first-instance probe (group AI): the one gate that shows a NON-ZERO
// `firstInstance` changing what a GPU produced. Every handle it names is
// `15 << 32` — a generation past the depth-clamp probe's `14 << 32` — so its
// live resources never land in another probe's slot in the shared page. It
// creates two images and two views, which those two types distinguish by index,
// and three buffers, which that type distinguishes the indirect probe's way;
// the module, the layout, the pipeline, the queue, the command buffer and the
// readback are each the only one of their kind at this generation.
//
// It is here because `Features::INDIRECT_FIRST_INSTANCE` is reported to callers
// off the browser's `indirect-first-instance` and nothing anywhere has ever
// carried a non-zero `firstInstance` to a browser. [`PROBE_INDIRECT_ARGS_BYTES`]
// sets it to zero in every structure it holds — core WebGPU accepts no other
// value — and no other probe shader reads
// [`@builtin(instance_index)`](PROBE_FIRST_INSTANCE_WGSL) at all, so a
// constant-colour fullscreen triangle could not have shown the difference even
// if one had. The feature was granted, reported through the seam, and exercised
// by nothing.
//
// **THE OBSERVABLE IS WHICH HALF OF THE TARGET WAS PAINTED.** A draw whose
// `firstInstance` a browser quietly dropped raises no error anywhere — the
// buffer is written, the pass runs, the readback resolves — so the probe draws
// the *same* half-width quad twice, through one pipeline and one args buffer,
// into two targets of the same size cleared to the same colour, and the only
// difference between the two draws is the `firstInstance` in the argument
// structure each reads. [`PROBE_FIRST_INSTANCE_WGSL`] shifts the quad right by
// `instance_index`, so `firstInstance = 0` paints the left half and
// `firstInstance = 1` the right one; the pair of readings is the claim. See
// [`probe_first_instance_pipeline_desc`] for the four readings and what each of
// them means.

/// Texels across and down each of the two colour targets. [`PROBE_READBACK_SIZE`]'s
/// figure, for its 256-byte-row reason.
pub const PROBE_FIRST_INSTANCE_SIZE: u32 = PROBE_READBACK_SIZE;

/// The colour both passes clear their targets to.
///
/// **The reading that means the quad did not land here**, which is what each
/// target's *other* half must show. It is not a channel permutation of
/// [`PROBE_FIRST_INSTANCE_DRAW_BYTES`] and its alpha differs, so no swap on the
/// way out can turn one reading into the other, and every colour channel is a
/// mid-tone — away from the `0` and `255` an untouched or saturated one reads
/// as.
pub const PROBE_FIRST_INSTANCE_CLEAR_BYTES: [u8; 4] = [35, 105, 175, 255];

/// The colour the fragment shader writes.
///
/// **The reading that means the quad landed here**, which is what the half the
/// instance index selects must show.
pub const PROBE_FIRST_INSTANCE_DRAW_BYTES: [u8; 4] = [200, 145, 55, 235];

/// How many argument structures each of the two draws reads: **one**.
///
/// The pair is not a stride walk — [`PROBE_INDIRECT_DRAWS`] is what holds the
/// padded stride, and holding it twice would prove nothing new. What separates
/// these two draws is the offset each starts at, and so the structure each
/// reads its `firstInstance` out of.
pub const PROBE_FIRST_INSTANCE_DRAWS: u32 = 1;

/// Where the draw that must paint the **left** half reads its arguments — the
/// start of the buffer, where [`PROBE_FIRST_INSTANCE_ARGS_BYTES`] puts the
/// structure whose `firstInstance` is zero.
pub const PROBE_FIRST_INSTANCE_ZERO_OFFSET: u64 = 0;

/// Where the draw that must paint the **right** half reads its arguments — two
/// [`PROBE_INDIRECT_TIGHT_STRIDE`]s in, past the decoy, where
/// [`PROBE_FIRST_INSTANCE_ARGS_BYTES`] puts the structure whose `firstInstance`
/// is one.
///
/// A multiple of 4, which is what `drawIndexedIndirect` requires of an
/// `indirectOffset`.
pub const PROBE_FIRST_INSTANCE_ONE_OFFSET: u64 = 2 * PROBE_INDIRECT_TIGHT_STRIDE as u64;

/// The args buffer's contents: the two argument structures the two draws read,
/// with a **decoy** between them, as the little-endian bytes WebGPU's
/// `drawIndexedIndirect` reads.
///
/// [`PROBE_INDIRECT_ARGS_BYTES`]'s layout and its habit — a wrong reading of the
/// buffer leaves the clear rather than a plausible picture. The first structure
/// draws the quad with `firstInstance = 0`; the decoy one tight stride in draws
/// nothing at all, so a second draw that ignored
/// [`PROBE_FIRST_INSTANCE_ONE_OFFSET`] and stepped by the tight stride leaves
/// its target untouched; and the structure at that offset draws the same quad
/// with `firstInstance = 1`.
///
/// **The two structures differ in `firstInstance` and in nothing else**, which
/// is what makes the two readings a comparison rather than two unrelated draws.
/// `the_first_instance_args_differ_in_first_instance_and_nothing_else` is what
/// holds them to that.
pub const PROBE_FIRST_INSTANCE_ARGS_BYTES: [u8; 60] = [
    // The structure at PROBE_FIRST_INSTANCE_ZERO_OFFSET — the quad, unshifted.
    6, 0, 0, 0, // indexCount = 6
    1, 0, 0, 0, // instanceCount = 1
    0, 0, 0, 0, // firstIndex = 0
    0, 0, 0, 0, // baseVertex = 0
    0, 0, 0, 0, // firstInstance = 0
    // The decoy, one tight stride in: what a walk that stepped by the packed
    // size would read as its second structure. It draws nothing, so that walk
    // leaves the clear.
    0, 0, 0, 0, // decoy indexCount = 0
    1, 0, 0, 0, // decoy instanceCount = 1
    0, 0, 0, 0, // decoy firstIndex = 0
    0, 0, 0, 0, // decoy baseVertex = 0
    0, 0, 0, 0, // decoy firstInstance = 0
    // The structure at PROBE_FIRST_INSTANCE_ONE_OFFSET — the same quad, one
    // instance along, which is the whole of what this probe reads back.
    6, 0, 0, 0, // indexCount = 6
    1, 0, 0, 0, // instanceCount = 1
    0, 0, 0, 0, // firstIndex = 0
    0, 0, 0, 0, // baseVertex = 0
    1, 0, 0, 0, // firstInstance = 1
];

/// The index buffer's contents, as the 12 little-endian bytes of six `Uint16`
/// indices `[0, 1, 2, 3, 4, 5]` — the two triangles of
/// [`PROBE_FIRST_INSTANCE_WGSL`]'s quad, in the order its corner array holds
/// them. Twelve bytes is a multiple of the 4 `queue.writeBuffer` requires, so
/// nothing pads it.
pub const PROBE_FIRST_INSTANCE_INDEX_BYTES: [u8; 12] = [0, 0, 1, 0, 2, 0, 3, 0, 4, 0, 5, 0];

/// The queue the first-instance probe names in its command encoder. `15 << 32`.
pub const PROBE_FIRST_INSTANCE_QUEUE: QueueHandle = probe_handle(15 << 32);

/// The command buffer the first-instance probe finishes its encoder into.
/// `15 << 32`.
pub const PROBE_FIRST_INSTANCE_COMMAND_BUFFER: CommandBufferHandle = probe_handle(15 << 32);

/// The in-flight readback the first-instance probe requests and polls.
/// `15 << 32`.
pub const PROBE_FIRST_INSTANCE_READBACK: ReadbackHandle = probe_handle(15 << 32);

/// The target the draw whose `firstInstance` is **zero** paints. `15 << 32`,
/// index `0`.
pub const PROBE_FIRST_INSTANCE_ZERO_IMAGE: ImageHandle = probe_handle(15 << 32);

/// The target the draw whose `firstInstance` is **one** paints. `15 << 32`,
/// index `1`.
pub const PROBE_FIRST_INSTANCE_ONE_IMAGE: ImageHandle = probe_handle((15 << 32) | 1);

/// Either target's descriptor — they are the same size, the same format and the
/// same usage, because the *only* difference the probe permits between the two
/// halves of its readback is the `firstInstance` the draw read.
#[must_use]
pub const fn probe_first_instance_image_desc(label: &'static str) -> ImageDesc<'static> {
    ImageDesc {
        label: Some(label),
        image_type: ImageType::D2,
        extent: Extent3d::d2(PROBE_FIRST_INSTANCE_SIZE, PROBE_FIRST_INSTANCE_SIZE),
        format: Format::Rgba8Unorm,
        mip_levels: 1,
        samples: 1,
        usage: ImageUsage::COLOR_ATTACHMENT.union(ImageUsage::TRANSFER_SRC),
    }
}

/// The zero draw's target view. `15 << 32`, index `0`.
pub const PROBE_FIRST_INSTANCE_ZERO_VIEW: ImageViewHandle = probe_handle(15 << 32);

/// The one draw's target view. `15 << 32`, index `1`.
pub const PROBE_FIRST_INSTANCE_ONE_VIEW: ImageViewHandle = probe_handle((15 << 32) | 1);

/// The view of the zero draw's target its pass renders into.
pub const PROBE_FIRST_INSTANCE_ZERO_VIEW_DESC: ImageViewDesc<'static> = ImageViewDesc {
    label: Some("crcbl-webgpu first-instance zero view"),
    image: PROBE_FIRST_INSTANCE_ZERO_IMAGE,
    view_type: ImageViewType::D2,
    format: Format::Rgba8Unorm,
    range: ImageSubresourceRange::all(Format::Rgba8Unorm),
};

/// The view of the one draw's target its pass renders into.
pub const PROBE_FIRST_INSTANCE_ONE_VIEW_DESC: ImageViewDesc<'static> = ImageViewDesc {
    label: Some("crcbl-webgpu first-instance one view"),
    image: PROBE_FIRST_INSTANCE_ONE_IMAGE,
    view_type: ImageViewType::D2,
    format: Format::Rgba8Unorm,
    range: ImageSubresourceRange::all(Format::Rgba8Unorm),
};

/// The buffer both targets are copied into and read back from. `15 << 32`,
/// index `0`.
pub const PROBE_FIRST_INSTANCE_BUFFER: BufferHandle = probe_handle(15 << 32);

/// How many bytes one target occupies in [`probe_first_instance_buffer_desc`]'s
/// buffer — and the offset the second target's copy lands at, since the first
/// starts at zero.
///
/// A multiple of 256 by construction, which is what `copyTextureToBuffer`
/// requires of a `bufferLayout.offset` here: [`PROBE_FIRST_INSTANCE_SIZE`] rows
/// of [`PROBE_FIRST_INSTANCE_SIZE`] `Rgba8Unorm` texels are 256-byte rows, so
/// any whole number of them is aligned.
pub const PROBE_FIRST_INSTANCE_BLOCK_BYTES: u64 =
    (PROBE_FIRST_INSTANCE_SIZE as u64) * (PROBE_FIRST_INSTANCE_SIZE as u64) * 4;

/// The readback buffer's descriptor — **both** targets, the zero draw's first.
///
/// One buffer rather than two, and one readback rather than two, on
/// [`probe_clamp_buffer_desc`]'s reasoning: the evidence is the *pair*, so there
/// is one answer and it either holds both blocks or holds nothing.
#[must_use]
pub const fn probe_first_instance_buffer_desc() -> BufferDesc<'static> {
    BufferDesc {
        label: Some("crcbl-webgpu first-instance buffer"),
        size: PROBE_FIRST_INSTANCE_BLOCK_BYTES * 2,
        usage: BufferUsage::TRANSFER_DST,
        memory: MemoryLocation::HostReadback,
    }
}

/// The indirect-args buffer handle `write_buffer` fills and both
/// `draw_indexed_indirect`s read. `15 << 32`, index `1`.
pub const PROBE_FIRST_INSTANCE_ARGS_BUFFER: BufferHandle = probe_handle((15 << 32) | 1);

/// The indirect-args buffer — [`PROBE_FIRST_INSTANCE_ARGS_BYTES`] on the device,
/// [`BufferUsage::INDIRECT`] so it can back both draws and
/// [`BufferUsage::TRANSFER_DST`] so `queue.writeBuffer` can fill it.
///
/// Sized from those bytes, which is what keeps the structure at
/// [`PROBE_FIRST_INSTANCE_ONE_OFFSET`] inside the buffer: WebGPU refuses a
/// `drawIndexedIndirect` whose `indirectOffset` leaves fewer than
/// [`PROBE_INDIRECT_TIGHT_STRIDE`] bytes behind it.
#[must_use]
pub const fn probe_first_instance_args_buffer_desc() -> BufferDesc<'static> {
    BufferDesc {
        label: Some("crcbl-webgpu first-instance args buffer"),
        size: PROBE_FIRST_INSTANCE_ARGS_BYTES.len() as u64,
        usage: BufferUsage::INDIRECT.union(BufferUsage::TRANSFER_DST),
        memory: MemoryLocation::DeviceLocal,
    }
}

/// The index buffer handle `write_buffer` fills and both passes bind.
/// `15 << 32`, index `2`.
pub const PROBE_FIRST_INSTANCE_INDEX_BUFFER: BufferHandle = probe_handle((15 << 32) | 2);

/// The index buffer — [`PROBE_FIRST_INSTANCE_INDEX_BYTES`] on the device,
/// [`BufferUsage::INDEX`] so the passes can bind it and
/// [`BufferUsage::TRANSFER_DST`] so `queue.writeBuffer` can fill it.
#[must_use]
pub const fn probe_first_instance_index_buffer_desc() -> BufferDesc<'static> {
    BufferDesc {
        label: Some("crcbl-webgpu first-instance index buffer"),
        size: PROBE_FIRST_INSTANCE_INDEX_BYTES.len() as u64,
        usage: BufferUsage::INDEX.union(BufferUsage::TRANSFER_DST),
        memory: MemoryLocation::DeviceLocal,
    }
}

/// The clear both passes load with — [`PROBE_FIRST_INSTANCE_CLEAR_BYTES`] in the
/// colour slot, and a depth and stencil slot neither pass has an attachment for.
#[must_use]
pub const fn probe_first_instance_clear_value() -> ClearValue {
    ClearValue {
        color: [
            unorm8(PROBE_FIRST_INSTANCE_CLEAR_BYTES[0]),
            unorm8(PROBE_FIRST_INSTANCE_CLEAR_BYTES[1]),
            unorm8(PROBE_FIRST_INSTANCE_CLEAR_BYTES[2]),
            unorm8(PROBE_FIRST_INSTANCE_CLEAR_BYTES[3]),
        ],
        depth: 0.0,
        stencil: 0,
    }
}

/// The colour attachment a first-instance pass writes — cleared to
/// [`PROBE_FIRST_INSTANCE_CLEAR_BYTES`] and stored, so the copy afterwards reads
/// what the draw left.
#[must_use]
pub const fn probe_first_instance_color_attachment(view: ImageViewHandle) -> ColorAttachment {
    ColorAttachment {
        view,
        resolve: None,
        load: LoadOp::Clear,
        store: StoreOp::Store,
        clear: probe_first_instance_clear_value(),
    }
}

/// The image→buffer copy that moves one target's texels into its block of the
/// readback buffer.
#[must_use]
pub const fn probe_first_instance_copy(image: ImageHandle, buffer_offset: u64) -> BufferImageCopy {
    BufferImageCopy {
        buffer: PROBE_FIRST_INSTANCE_BUFFER,
        buffer_offset,
        buffer_row_length: 0,
        buffer_image_height: 0,
        image,
        image_subresource: ImageSubresourceLayers {
            aspect: ImageAspect::COLOR,
            mip: 0,
            base_layer: 0,
            layer_count: 1,
        },
        image_offset: Offset3d { x: 0, y: 0, z: 0 },
        image_extent: Extent3d::d2(PROBE_FIRST_INSTANCE_SIZE, PROBE_FIRST_INSTANCE_SIZE),
    }
}

/// A half-width quad in a flat colour, shifted right by the instance index.
///
/// **No vertex buffers**, [`PROBE_DRAW_WGSL`]'s trick: `vsMain` positions from
/// `@builtin(vertex_index)` alone, out of a six-corner array the index buffer
/// walks as two triangles. The quad spans `-1..0` in clip space — the left half
/// of the target — and `f32(instance)` slides it one full half to the right, so
/// instance `0` paints the left half and instance `1` the right one and neither
/// touches the other's texels.
///
/// **`@builtin(instance_index)` is the whole of the fixture.** WebGPU defines it
/// as the draw's `firstInstance` plus the instance number, and both draws here
/// have `instanceCount = 1` — so it *is* the `firstInstance` the argument
/// structure carried, and which half comes back painted is what says whether
/// that number reached the GPU. A shader that ignored it would paint the same
/// half in both targets, which is the reading group AI calls a failure.
///
/// **Each channel is spelled `n.0/255.0`**, the byte the readback is compared
/// against divided by the `Rgba8Unorm` maximum, rather than a decimal that would
/// have to be kept in step by hand.
/// `the_first_instance_wgsl_paints_the_colour_the_gate_asserts` is what holds
/// the string to the constants, and
/// `the_first_instance_wgsl_shifts_the_quad_by_the_instance_index` what holds it
/// to reading the builtin at all.
pub const PROBE_FIRST_INSTANCE_WGSL: &str = concat!(
    "@vertex fn vsMain(@builtin(vertex_index) vertex: u32, ",
    "@builtin(instance_index) instance: u32) -> @builtin(position) vec4<f32> { ",
    "var corners = array<vec2<f32>, 6>(",
    "vec2<f32>(-1.0, -1.0), vec2<f32>(0.0, -1.0), vec2<f32>(-1.0, 1.0), ",
    "vec2<f32>(0.0, -1.0), vec2<f32>(0.0, 1.0), vec2<f32>(-1.0, 1.0)); ",
    "let corner = corners[vertex]; ",
    "return vec4<f32>(corner.x + f32(instance), corner.y, 0.0, 1.0); } ",
    "@fragment fn fsMain() -> @location(0) vec4<f32> { return vec4<f32>(",
    "200.0/255.0, 145.0/255.0, 55.0/255.0, 235.0/255.0); }"
);

/// The shader module the first-instance probe's frame creates. WGSL only, on
/// [`PROBE_GRAPHICS_SHADER_MODULE_DESC`]'s terms.
pub const PROBE_FIRST_INSTANCE_SHADER_MODULE_DESC: ShaderModuleDesc<'static> = ShaderModuleDesc {
    label: Some("crcbl-webgpu first-instance shader"),
    spirv: &[],
    wgsl: Some(PROBE_FIRST_INSTANCE_WGSL),
    msl: None,
    dxil: &[],
};

/// The shader-module handle the first-instance pipeline names. `15 << 32`.
pub const PROBE_FIRST_INSTANCE_SHADER_MODULE: ShaderModuleHandle = probe_handle(15 << 32);

/// The pipeline-layout handle the first-instance pipeline is built against.
/// `15 << 32`.
pub const PROBE_FIRST_INSTANCE_PIPELINE_LAYOUT: PipelineLayoutHandle = probe_handle(15 << 32);

/// The pipeline layout the first-instance probe's frame creates. **Empty** — the
/// shaders bind nothing.
pub const PROBE_FIRST_INSTANCE_PIPELINE_LAYOUT_DESC: PipelineLayoutDesc<'static> =
    PipelineLayoutDesc {
        label: Some("crcbl-webgpu first-instance pipeline layout"),
        bind_group_layouts: &[],
        push_constants: None,
    };

/// The pipeline handle both passes bind. `15 << 32`.
///
/// **One pipeline, not two.** The depth-clamp probe needs a pair because the
/// flag it is testing lives in the pipeline; `firstInstance` lives in the
/// argument structure, so a second pipeline would be a second thing that could
/// differ and nothing that could be tested.
pub const PROBE_FIRST_INSTANCE_PIPELINE: GraphicsPipelineHandle = probe_handle(15 << 32);

/// The one colour target [`probe_first_instance_pipeline_desc`] writes — opaque,
/// so a surviving fragment's colour reaches the texel exactly rather than
/// blended with the clear underneath it.
pub const PROBE_FIRST_INSTANCE_COLOR_TARGETS: [ColorTargetState; 1] = [ColorTargetState {
    format: Format::Rgba8Unorm,
    blend: None,
    write_mask: ColorWrites::ALL,
}];

/// The pipeline both first-instance passes draw the quad through.
///
/// # The four readings, and why only one of them is a pass
///
/// Both passes draw [`PROBE_FIRST_INSTANCE_WGSL`]'s half-width quad into targets
/// cleared to [`PROBE_FIRST_INSTANCE_CLEAR_BYTES`], through this pipeline and
/// off [`PROBE_FIRST_INSTANCE_ARGS_BYTES`]; what separates them is the
/// `firstInstance` in the structure each reads. Reading the zero draw's block
/// first and the one draw's block second:
///
/// * **left, right** — the only pass. The `firstInstance` in the argument
///   structure reached the shader's `instance_index`, and the two draws landed
///   a half-target apart because of it.
/// * **left, left** — the second draw's `firstInstance` reached nothing: it was
///   dropped on the wire, or the browser read the arguments and ignored the
///   field. Both draws behaved as the zero one, which is the state this probe
///   was written to end.
/// * **right, right** — both draws were shifted, so something other than the
///   argument structure is deciding the instance index and the pair proves
///   nothing. That is the probe's own control failing rather than the browser.
/// * **right, left** — inverted: the two passes, the two offsets or the two
///   copies were crossed, and the non-zero `firstInstance` is on the draw that
///   was meant to be the control.
///
/// The control is not optional. Without it, a shader that quietly shifted every
/// instance would paint the right half whatever `firstInstance` did, and the
/// gate would be green and worthless.
///
/// The rest is the shape [`PROBE_GRAPHICS_PIPELINE_DESC`] settled on: a
/// [`PrimitiveTopology::TriangleList`] with counter-clockwise winding, no culling
/// — so neither triangle's winding is a second reason it could disappear — no
/// depth-stencil state, and a single-sampled, unblended `Rgba8Unorm` target.
#[must_use]
pub const fn probe_first_instance_pipeline_desc() -> GraphicsPipelineDesc<'static> {
    GraphicsPipelineDesc {
        label: Some("crcbl-webgpu first-instance pipeline"),
        layout: PROBE_FIRST_INSTANCE_PIPELINE_LAYOUT,
        vertex: ShaderEntry {
            module: PROBE_FIRST_INSTANCE_SHADER_MODULE,
            entry_point: "vsMain",
        },
        fragment: Some(ShaderEntry {
            module: PROBE_FIRST_INSTANCE_SHADER_MODULE,
            entry_point: "fsMain",
        }),
        primitive: PrimitiveState {
            topology: PrimitiveTopology::TriangleList,
            front_face: FrontFace::Ccw,
            cull_mode: CullMode::None,
            polygon_mode: PolygonMode::Fill,
            depth_clamp: false,
        },
        depth_stencil: None,
        multisample: MultisampleState {
            samples: 1,
            alpha_to_coverage: false,
        },
        color_targets: &PROBE_FIRST_INSTANCE_COLOR_TARGETS,
    }
}

// The texture-sampling probe (group AJ): the one gate that shows a texture
// reaching a fragment shader. Every handle it names is `16 << 32` — a
// generation past the first-instance probe's `15 << 32` — so its live resources
// never land in another probe's slot in the shared page. It creates two images
// and two views, which those two types distinguish by index, and two buffers,
// which that type distinguishes the same way; the sampler, the bind-group
// layout, the bind group, the module, the pipeline layout, the pipeline, the
// queue, the command buffer and the readback are each the only one of their
// kind at this generation.
//
// It is here because [`BindingKind::SampledImage`] and [`BindingKind::Sampler`]
// had never been exercised past *creation*. [`PROBE_BIND_GROUP_LAYOUT_ENTRIES`]
// declares both, and group M asks a browser to build that layout — but a
// `GPUBindGroupLayout` reports its `label` and nothing else, so what group M can
// hold it to is that the device queued no error. No probe shader had ever
// contained a `textureSample` at all: the seam could describe a sampled-image
// binding and nothing had ever shown that a texture bound through one reaches a
// fragment shader, let alone that the texel it delivers is the right one.
//
// **THE OBSERVABLE IS WHICH COLOUR EACH QUADRANT OF THE TARGET CAME BACK AS.** A
// sampler bound to the wrong slot, a view resolved out of the wrong table, an
// axis flipped between the vertex shader and the texture — none of them raises
// an error anywhere. The pass runs, the readback resolves, and a plausible
// picture comes back. So the source image carries **four different colours, one
// per texel**, the fullscreen quad maps the whole source over the whole target,
// and the four quadrants that come back are the claim. See
// [`probe_texture_sample_pipeline_desc`] for which wrong reading each quadrant
// rules out.
//
// **NO FEATURE GATES IT.** Sampling a `rgba8unorm` texture is core WebGPU: there
// is no adapter that can refuse this and no device that can withhold it, so
// unlike the depth-clamp probe (group AH) and the first-instance one (group AI)
// this probe has no `Unsupported` state. Its codes are
// [`DRAW_UNASKED`]'s seven, not those two probes' eight, precisely so there is
// no arm a runner could take that reads as covered while proving nothing.

/// Texels across and down the colour target the sampling pass draws into and
/// reads back. [`PROBE_READBACK_SIZE`]'s figure, for its 256-byte-row reason.
pub const PROBE_TEXTURE_SAMPLE_SIZE: u32 = PROBE_READBACK_SIZE;

/// Texels across and down the **source** image — the one the shader samples.
///
/// Two, which is the smallest image with a quadrant to put each colour in. One
/// texel could not tell "sampled the texture" from "returned a constant"; a
/// single row could not tell a flipped V axis from a correct one; a single
/// column could not tell a flipped U. Two by two is the smallest fixture where
/// every one of those readings differs from every other.
pub const PROBE_TEXTURE_SAMPLE_SOURCE_SIZE: u32 = 2;

/// How many corners [`PROBE_TEXTURE_SAMPLE_WGSL`]'s array holds, and so the
/// vertex count the draw records: two triangles of a quad, with no index buffer
/// and no vertex buffer.
pub const PROBE_TEXTURE_SAMPLE_CORNERS: u32 = 6;

/// The **padded** row pitch of [`PROBE_TEXTURE_SAMPLE_UPLOAD_BYTES`], in texels.
///
/// A `copyBufferToTexture` whose copy is more than one row deep must name a
/// `bytesPerRow` that is a multiple of 256, and this image is two rows deep. Its
/// own row is `PROBE_TEXTURE_SAMPLE_SOURCE_SIZE` `Rgba8Unorm` texels — eight
/// bytes — so the upload cannot be tight and the second row starts 256 bytes in
/// with the space between them unread. [`PROBE_READBACK_SIZE`]'s figure again
/// and for its reason: this many `Rgba8Unorm` texels is exactly that alignment.
pub const PROBE_TEXTURE_SAMPLE_UPLOAD_ROW_TEXELS: u32 = PROBE_READBACK_SIZE;

/// The source texel the **top-left** quadrant of the target must come back as.
///
/// # Why these four colours, and not four arbitrary ones
///
/// The four are pairwise distinct as *multisets*, not merely as tuples: sort
/// each one's `r`, `g` and `b` and no two agree, and no colour's own three
/// channels agree either. So a path that swapped two channels on the way out
/// cannot turn any of the four into any other — including into itself, which is
/// what a same-colour-in-every-quadrant fixture could not have caught.
/// [`PROBE_FIRST_INSTANCE_CLEAR_BYTES`]'s reasoning, applied across four values
/// rather than two.
///
/// Their alphas are pairwise distinct too, and none of them is `255`: an alpha
/// channel dropped somewhere between the upload and the readback reads back as
/// opaque, and a fixture whose alphas were all `255` would call that a pass.
///
/// Every channel is a mid-tone — away from the `0` and `255` an untouched or
/// saturated one reads as. `the_four_texture_sample_colours_survive_a_channel_swap`
/// is what holds all of that to the constants.
pub const PROBE_TEXTURE_SAMPLE_TOP_LEFT_BYTES: [u8; 4] = [43, 99, 214, 233];

/// The source texel the **top-right** quadrant of the target must come back as.
/// See [`PROBE_TEXTURE_SAMPLE_TOP_LEFT_BYTES`] for why the four differ the way
/// they do.
pub const PROBE_TEXTURE_SAMPLE_TOP_RIGHT_BYTES: [u8; 4] = [214, 62, 33, 191];

/// The source texel the **bottom-left** quadrant of the target must come back
/// as. See [`PROBE_TEXTURE_SAMPLE_TOP_LEFT_BYTES`].
pub const PROBE_TEXTURE_SAMPLE_BOTTOM_LEFT_BYTES: [u8; 4] = [88, 176, 71, 143];

/// The source texel the **bottom-right** quadrant of the target must come back
/// as. See [`PROBE_TEXTURE_SAMPLE_TOP_LEFT_BYTES`].
pub const PROBE_TEXTURE_SAMPLE_BOTTOM_RIGHT_BYTES: [u8; 4] = [131, 120, 245, 90];

/// The colour the pass clears its target to.
///
/// **The reading that means no fragment reached the target at all**, which the
/// four above cannot express between them: a quad that produced no fragments
/// leaves this, and a gate that only knew the four would report it as "the wrong
/// colour" rather than "nothing was drawn". Held to the same multiset rule as
/// the four, so it cannot be confused with any of them by a channel swap either.
pub const PROBE_TEXTURE_SAMPLE_CLEAR_BYTES: [u8; 4] = [150, 30, 105, 60];

/// The upload buffer's contents: the four source texels laid out the way
/// `copyBufferToTexture` reads them, with the padding
/// [`PROBE_TEXTURE_SAMPLE_UPLOAD_ROW_TEXELS`] requires between the two rows.
///
/// Built rather than written out, because all but sixteen of these bytes are
/// padding the copy never reads. The two texels of the top row sit at the start;
/// the two of the bottom row sit one padded row in. Two padded rows long, which
/// is `rowsPerImage` × `bytesPerRow` and so comfortably past the
/// `(rows - 1) × bytesPerRow + last row` a copy of this shape actually needs.
///
/// `the_texture_sample_upload_places_each_colour_in_its_own_texel` is what holds
/// the layout to the four constants.
pub const PROBE_TEXTURE_SAMPLE_UPLOAD_BYTES: [u8; PROBE_TEXTURE_SAMPLE_UPLOAD_ROW_TEXELS as usize
    * 4
    * 2] = {
    let row = PROBE_TEXTURE_SAMPLE_UPLOAD_ROW_TEXELS as usize * 4;
    let mut bytes = [0u8; PROBE_TEXTURE_SAMPLE_UPLOAD_ROW_TEXELS as usize * 4 * 2];
    let mut channel = 0;
    while channel < 4 {
        bytes[channel] = PROBE_TEXTURE_SAMPLE_TOP_LEFT_BYTES[channel];
        bytes[4 + channel] = PROBE_TEXTURE_SAMPLE_TOP_RIGHT_BYTES[channel];
        bytes[row + channel] = PROBE_TEXTURE_SAMPLE_BOTTOM_LEFT_BYTES[channel];
        bytes[row + 4 + channel] = PROBE_TEXTURE_SAMPLE_BOTTOM_RIGHT_BYTES[channel];
        channel += 1;
    }
    bytes
};

/// The queue the texture-sampling probe names in its command encoder.
/// `16 << 32`.
pub const PROBE_TEXTURE_SAMPLE_QUEUE: QueueHandle = probe_handle(16 << 32);

/// The command buffer the texture-sampling probe finishes its encoder into.
/// `16 << 32`.
pub const PROBE_TEXTURE_SAMPLE_COMMAND_BUFFER: CommandBufferHandle = probe_handle(16 << 32);

/// The in-flight readback the texture-sampling probe requests and polls.
/// `16 << 32`.
pub const PROBE_TEXTURE_SAMPLE_READBACK: ReadbackHandle = probe_handle(16 << 32);

/// The image the four colours are uploaded into and the shader samples.
/// `16 << 32`, index `0`.
pub const PROBE_TEXTURE_SAMPLE_SOURCE_IMAGE: ImageHandle = probe_handle(16 << 32);

/// The image the pass draws into and the copy reads back. `16 << 32`, index `1`.
pub const PROBE_TEXTURE_SAMPLE_TARGET_IMAGE: ImageHandle = probe_handle((16 << 32) | 1);

/// The source image's descriptor — [`ImageUsage::SAMPLED`] so a bind group can
/// name a view of it, and [`ImageUsage::TRANSFER_DST`] so the upload copy can
/// fill it. One mip level and one sample, which is what makes
/// [`PROBE_TEXTURE_SAMPLE_SAMPLER_DESC`]'s lod clamp and mip filter unable to
/// change what comes back.
pub const PROBE_TEXTURE_SAMPLE_SOURCE_IMAGE_DESC: ImageDesc<'static> = ImageDesc {
    label: Some("crcbl-webgpu texture-sample source image"),
    image_type: ImageType::D2,
    extent: Extent3d::d2(
        PROBE_TEXTURE_SAMPLE_SOURCE_SIZE,
        PROBE_TEXTURE_SAMPLE_SOURCE_SIZE,
    ),
    format: Format::Rgba8Unorm,
    mip_levels: 1,
    samples: 1,
    usage: ImageUsage::TRANSFER_DST.union(ImageUsage::SAMPLED),
};

/// The target's descriptor — the shape every readback probe here uses, at
/// [`PROBE_TEXTURE_SAMPLE_SIZE`].
pub const PROBE_TEXTURE_SAMPLE_TARGET_IMAGE_DESC: ImageDesc<'static> =
    probe_sampled_quad_target_image_desc("crcbl-webgpu texture-sample target image");

/// The view of the source the bind group binds. `16 << 32`, index `0`.
pub const PROBE_TEXTURE_SAMPLE_SOURCE_VIEW: ImageViewHandle = probe_handle(16 << 32);

/// The view of the target the pass renders into. `16 << 32`, index `1`.
pub const PROBE_TEXTURE_SAMPLE_TARGET_VIEW: ImageViewHandle = probe_handle((16 << 32) | 1);

/// The source view's descriptor — the whole image, in the image's own format.
pub const PROBE_TEXTURE_SAMPLE_SOURCE_VIEW_DESC: ImageViewDesc<'static> = ImageViewDesc {
    label: Some("crcbl-webgpu texture-sample source view"),
    image: PROBE_TEXTURE_SAMPLE_SOURCE_IMAGE,
    view_type: ImageViewType::D2,
    format: Format::Rgba8Unorm,
    range: ImageSubresourceRange::all(Format::Rgba8Unorm),
};

/// The target view's descriptor.
pub const PROBE_TEXTURE_SAMPLE_TARGET_VIEW_DESC: ImageViewDesc<'static> =
    probe_sampled_quad_target_view_desc(
        "crcbl-webgpu texture-sample target view",
        PROBE_TEXTURE_SAMPLE_TARGET_IMAGE,
    );

/// The buffer `write_buffer` fills with [`PROBE_TEXTURE_SAMPLE_UPLOAD_BYTES`]
/// and the upload copy reads out of. `16 << 32`, index `0`.
pub const PROBE_TEXTURE_SAMPLE_UPLOAD_BUFFER: BufferHandle = probe_handle(16 << 32);

/// The upload buffer — [`BufferUsage::TRANSFER_DST`] so `queue.writeBuffer` can
/// fill it and [`BufferUsage::TRANSFER_SRC`] so the copy into the image can read
/// it. `DeviceLocal`, on [`probe_first_instance_args_buffer_desc`]'s terms.
#[must_use]
pub const fn probe_texture_sample_upload_buffer_desc() -> BufferDesc<'static> {
    BufferDesc {
        label: Some("crcbl-webgpu texture-sample upload buffer"),
        size: PROBE_TEXTURE_SAMPLE_UPLOAD_BYTES.len() as u64,
        usage: BufferUsage::TRANSFER_SRC.union(BufferUsage::TRANSFER_DST),
        memory: MemoryLocation::DeviceLocal,
    }
}

/// The buffer the target is copied into and read back from. `16 << 32`,
/// index `1`.
pub const PROBE_TEXTURE_SAMPLE_BUFFER: BufferHandle = probe_handle((16 << 32) | 1);

/// How many bytes the target occupies in the readback buffer, which is the whole
/// of it: one target, one block, unlike the two the depth-clamp and
/// first-instance probes each read back.
pub const PROBE_TEXTURE_SAMPLE_BLOCK_BYTES: u64 =
    (PROBE_TEXTURE_SAMPLE_SIZE as u64) * (PROBE_TEXTURE_SAMPLE_SIZE as u64) * 4;

/// The readback buffer's descriptor.
#[must_use]
pub const fn probe_texture_sample_buffer_desc() -> BufferDesc<'static> {
    BufferDesc {
        label: Some("crcbl-webgpu texture-sample buffer"),
        size: PROBE_TEXTURE_SAMPLE_BLOCK_BYTES,
        usage: BufferUsage::TRANSFER_DST,
        memory: MemoryLocation::HostReadback,
    }
}

/// The sampler the bind group binds. `16 << 32`.
pub const PROBE_TEXTURE_SAMPLE_SAMPLER: SamplerHandle = probe_handle(16 << 32);

/// The sampler the fragment shader samples through.
///
/// **[`FilterMode::Nearest`] on all three filters, and that is the whole point.**
/// Every texel of the target must come back as one of the four source texels
/// exactly; a linear filter would blend across the source's two-texel span and
/// hand back gradients no byte comparison could name. `PROBE_SAMPLER_DESC` is
/// linear for the opposite reason — it exists to be *refused or accepted* by a
/// browser and never sampled through.
///
/// **[`SamplerAddressMode::ClampToEdge`] on all three axes**, so a `u` or `v` a
/// hair outside `0..1` cannot wrap round to the opposite texel and turn a flipped
/// axis into a reading that still looks right.
///
/// **`compare` is `None`.** A comparison sampler is a `'comparison'` binding in
/// WebGPU and can only be bound to a `texture_depth_*`; this one is bound
/// alongside a float texture, which is the pairing
/// [`PROBE_TEXTURE_SAMPLE_LAYOUT_ENTRIES`] declares.
///
/// `lod_max` is [`f32::MAX`], the seam's "no limit" sentinel and the value
/// `PROBE_SAMPLER_DESC` already puts in front of a real `createSampler`. The
/// source has one mip level, so no clamp here can change which one is read.
pub const PROBE_TEXTURE_SAMPLE_SAMPLER_DESC: SamplerDesc<'static> = SamplerDesc {
    label: Some("crcbl-webgpu texture-sample sampler"),
    mag_filter: FilterMode::Nearest,
    min_filter: FilterMode::Nearest,
    mip_filter: FilterMode::Nearest,
    address_mode: [
        SamplerAddressMode::ClampToEdge,
        SamplerAddressMode::ClampToEdge,
        SamplerAddressMode::ClampToEdge,
    ],
    lod_min: 0.0,
    lod_max: f32::MAX,
    anisotropy: 1.0,
    compare: None,
};

/// The bind-group layout handle the pipeline layout is built from. `16 << 32`.
pub const PROBE_TEXTURE_SAMPLE_BIND_GROUP_LAYOUT: BindGroupLayoutHandle = probe_handle(16 << 32);

/// The two slots [`PROBE_TEXTURE_SAMPLE_WGSL`] declares, in the order it
/// declares them.
///
/// **The first [`BindingKind::SampledImage`] and [`BindingKind::Sampler`]
/// anywhere that a shader actually reads through.** The pair in
/// [`PROBE_BIND_GROUP_LAYOUT_ENTRIES`] and the pair in
/// [`PROBE_GROUP_LAYOUT_ENTRIES`] are declared and built and never sampled from;
/// these two are named by `@group(0) @binding(0)` and `@binding(1)` in the
/// shader below.
///
/// Both are [`ShaderStages::FRAGMENT`], which is where `textureSample` is legal.
pub const PROBE_TEXTURE_SAMPLE_LAYOUT_ENTRIES: [BindGroupLayoutEntry; 2] = [
    BindGroupLayoutEntry {
        binding: 0,
        visibility: ShaderStages::FRAGMENT,
        kind: BindingKind::SampledImage {
            view_type: ImageViewType::D2,
            sample_type: SampleType::Float,
        },
        count: 1,
        flags: BindingFlags::empty(),
    },
    BindGroupLayoutEntry {
        binding: 1,
        visibility: ShaderStages::FRAGMENT,
        kind: BindingKind::Sampler { comparison: false },
        count: 1,
        flags: BindingFlags::empty(),
    },
];

/// The layout the sampling bind group conforms to.
pub const PROBE_TEXTURE_SAMPLE_BIND_GROUP_LAYOUT_DESC: BindGroupLayoutDesc<'static> =
    BindGroupLayoutDesc {
        label: Some("crcbl-webgpu texture-sample layout"),
        entries: &PROBE_TEXTURE_SAMPLE_LAYOUT_ENTRIES,
    };

/// The bind group the pass binds. `16 << 32`.
pub const PROBE_TEXTURE_SAMPLE_BIND_GROUP: BindGroupHandle = probe_handle(16 << 32);

/// What the bind group binds: the source's view, then the sampler.
///
/// The two handles are the same eight bytes as each other and resolve in
/// different tables, which is [`PROBE_BIND_GROUP_ENTRIES`]'s point — and here a
/// replayer that crossed them would not merely queue an error, it would hand the
/// shader the wrong object and the readback is where that shows.
pub const PROBE_TEXTURE_SAMPLE_BIND_GROUP_ENTRIES: [BindGroupEntry; 2] = [
    BindGroupEntry {
        binding: 0,
        array_index: 0,
        resource: BindingResource::ImageView(PROBE_TEXTURE_SAMPLE_SOURCE_VIEW),
    },
    BindGroupEntry {
        binding: 1,
        array_index: 0,
        resource: BindingResource::Sampler(PROBE_TEXTURE_SAMPLE_SAMPLER),
    },
];

/// The bind group's descriptor.
pub const PROBE_TEXTURE_SAMPLE_BIND_GROUP_DESC: BindGroupDesc<'static> = BindGroupDesc {
    label: Some("crcbl-webgpu texture-sample bind group"),
    layout: PROBE_TEXTURE_SAMPLE_BIND_GROUP_LAYOUT,
    entries: &PROBE_TEXTURE_SAMPLE_BIND_GROUP_ENTRIES,
    variable_count: None,
};

/// The clear the pass loads with — [`PROBE_TEXTURE_SAMPLE_CLEAR_BYTES`] in the
/// colour slot, and a depth and stencil slot the pass has no attachment for.
#[must_use]
pub const fn probe_texture_sample_clear_value() -> ClearValue {
    ClearValue {
        color: [
            unorm8(PROBE_TEXTURE_SAMPLE_CLEAR_BYTES[0]),
            unorm8(PROBE_TEXTURE_SAMPLE_CLEAR_BYTES[1]),
            unorm8(PROBE_TEXTURE_SAMPLE_CLEAR_BYTES[2]),
            unorm8(PROBE_TEXTURE_SAMPLE_CLEAR_BYTES[3]),
        ],
        depth: 0.0,
        stencil: 0,
    }
}

/// The colour attachment the sampling pass writes —
/// [`probe_sampled_quad_color_attachment`] on this probe's view.
#[must_use]
pub const fn probe_texture_sample_color_attachment() -> ColorAttachment {
    probe_sampled_quad_color_attachment(PROBE_TEXTURE_SAMPLE_TARGET_VIEW)
}

/// The buffer→image copy that puts the four colours into the source image.
///
/// `buffer_row_length` is [`PROBE_TEXTURE_SAMPLE_UPLOAD_ROW_TEXELS`] and not `0`:
/// the seam spells "tightly packed" as `0`, and a tight row here would be eight
/// bytes, which is the one thing WebGPU will not accept from a copy two rows
/// deep. `buffer_image_height` stays `0`, which is the copy's own height and
/// carries no alignment rule.
#[must_use]
pub const fn probe_texture_sample_upload_copy() -> BufferImageCopy {
    BufferImageCopy {
        buffer: PROBE_TEXTURE_SAMPLE_UPLOAD_BUFFER,
        buffer_offset: 0,
        buffer_row_length: PROBE_TEXTURE_SAMPLE_UPLOAD_ROW_TEXELS,
        buffer_image_height: 0,
        image: PROBE_TEXTURE_SAMPLE_SOURCE_IMAGE,
        image_subresource: ImageSubresourceLayers {
            aspect: ImageAspect::COLOR,
            mip: 0,
            base_layer: 0,
            layer_count: 1,
        },
        image_offset: Offset3d { x: 0, y: 0, z: 0 },
        image_extent: Extent3d::d2(
            PROBE_TEXTURE_SAMPLE_SOURCE_SIZE,
            PROBE_TEXTURE_SAMPLE_SOURCE_SIZE,
        ),
    }
}

/// The image→buffer copy that moves the target's texels into the readback
/// buffer — [`probe_sampled_quad_readback_copy`] on this probe's handles.
#[must_use]
pub const fn probe_texture_sample_readback_copy() -> BufferImageCopy {
    probe_sampled_quad_readback_copy(
        PROBE_TEXTURE_SAMPLE_BUFFER,
        PROBE_TEXTURE_SAMPLE_TARGET_IMAGE,
    )
}

/// A fullscreen quad that samples the whole source over the whole target.
///
/// **No vertex buffers**, [`PROBE_DRAW_WGSL`]'s trick: `vsMain` positions from
/// `@builtin(vertex_index)` alone, out of a
/// [`PROBE_TEXTURE_SAMPLE_CORNERS`]-corner array covering clip space twice over
/// as two triangles.
///
/// **`textureSample` is the whole of the fixture**, and the first anywhere in
/// this crate. The vertex shader hands the fragment shader a `uv`, and what
/// comes out is whatever the sampler reads at it — a shader that returned a
/// literal would compile, run and paint one flat colour, which is the reading
/// group AJ calls a failure.
///
/// **The `uv` is derived from the clip-space corner, and its `y` is flipped.**
/// Clip space runs `y` up and texture space runs `v` down, so `y = +1` — the row
/// the readback hands back *first* — has to be `v = 0`, the source's top row.
/// That is what `0.5 - corner.y * 0.5` is; write `0.5 + corner.y * 0.5` and the
/// two rows of the source arrive swapped, which is the failure group AJ names as
/// a flipped V axis. `u` needs no flip: clip `x` and texture `u` both run right.
///
/// `the_texture_sample_wgsl_samples_the_bound_texture` and
/// `the_texture_sample_wgsl_flips_v_and_not_u` hold the string to both halves.
pub const PROBE_TEXTURE_SAMPLE_WGSL: &str = concat!(
    "struct Varyings { @builtin(position) position: vec4<f32>, ",
    "@location(0) uv: vec2<f32> }; ",
    "@group(0) @binding(0) var source: texture_2d<f32>; ",
    "@group(0) @binding(1) var source_sampler: sampler; ",
    "@vertex fn vsMain(@builtin(vertex_index) vertex: u32) -> Varyings { ",
    "var corners = array<vec2<f32>, 6>(",
    "vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, -1.0), vec2<f32>(-1.0, 1.0), ",
    "vec2<f32>(1.0, -1.0), vec2<f32>(1.0, 1.0), vec2<f32>(-1.0, 1.0)); ",
    "let corner = corners[vertex]; ",
    "var varyings: Varyings; ",
    "varyings.position = vec4<f32>(corner.x, corner.y, 0.0, 1.0); ",
    "varyings.uv = vec2<f32>(0.5 + corner.x * 0.5, 0.5 - corner.y * 0.5); ",
    "return varyings; } ",
    "@fragment fn fsMain(varyings: Varyings) -> @location(0) vec4<f32> { ",
    "return textureSample(source, source_sampler, varyings.uv); }"
);

/// The shader module the texture-sampling probe's frame creates. WGSL only, on
/// [`PROBE_GRAPHICS_SHADER_MODULE_DESC`]'s terms.
pub const PROBE_TEXTURE_SAMPLE_SHADER_MODULE_DESC: ShaderModuleDesc<'static> = ShaderModuleDesc {
    label: Some("crcbl-webgpu texture-sample shader"),
    spirv: &[],
    wgsl: Some(PROBE_TEXTURE_SAMPLE_WGSL),
    msl: None,
    dxil: &[],
};

/// The shader-module handle the sampling pipeline names. `16 << 32`.
pub const PROBE_TEXTURE_SAMPLE_SHADER_MODULE: ShaderModuleHandle = probe_handle(16 << 32);

/// The pipeline-layout handle the sampling pipeline is built against.
/// `16 << 32`.
pub const PROBE_TEXTURE_SAMPLE_PIPELINE_LAYOUT: PipelineLayoutHandle = probe_handle(16 << 32);

/// The one set the sampling pipeline layout names — the layout the texture and
/// the sampler are declared in. **Not empty**, unlike every other pipeline
/// layout in this module: this is the first probe whose shader binds anything at
/// all.
pub const PROBE_TEXTURE_SAMPLE_SET_LAYOUTS: [BindGroupLayoutHandle; 1] =
    [PROBE_TEXTURE_SAMPLE_BIND_GROUP_LAYOUT];

/// The pipeline layout the texture-sampling probe's frame creates.
pub const PROBE_TEXTURE_SAMPLE_PIPELINE_LAYOUT_DESC: PipelineLayoutDesc<'static> =
    PipelineLayoutDesc {
        label: Some("crcbl-webgpu texture-sample pipeline layout"),
        bind_group_layouts: &PROBE_TEXTURE_SAMPLE_SET_LAYOUTS,
        push_constants: None,
    };

/// The pipeline handle the pass binds. `16 << 32`.
pub const PROBE_TEXTURE_SAMPLE_PIPELINE: GraphicsPipelineHandle = probe_handle(16 << 32);

/// The one colour target [`probe_texture_sample_pipeline_desc`] writes.
///
/// **Unblended, and that is load-bearing here rather than incidental.** The
/// four source alphas are all below `255`; with a blend state on, each sampled
/// colour would be mixed with the clear underneath it and the readback would
/// carry neither. `ColorWrites::ALL` for the same reason — a mask that dropped
/// alpha would leave the clear's alpha in place and make the four colours'
/// alphas unobservable.
pub const PROBE_TEXTURE_SAMPLE_COLOR_TARGETS: [ColorTargetState; 1] = [ColorTargetState {
    format: Format::Rgba8Unorm,
    blend: None,
    write_mask: ColorWrites::ALL,
}];

/// The pipeline the sampling pass draws its quad through.
///
/// # The readings, and which part of the assertion rules each of them out
///
/// The pass clears the target to [`PROBE_TEXTURE_SAMPLE_CLEAR_BYTES`] and draws
/// a quad over all of it, sampling a two-by-two source whose four texels are
/// four different colours. Each quadrant of the readback must be, uniformly, the
/// source texel that lies in the same corner:
///
/// * **the four quadrants hold the four colours, each in its own corner** — the
///   only pass. A texture reached the fragment shader and the texel it delivered
///   was the right one.
/// * **all four quadrants hold one colour** — the shader returned a constant, or
///   the sampler read one texel for every `uv`. Caught by the four colours being
///   four *different* colours: no single value satisfies more than one quadrant.
/// * **top and bottom exchanged** — the V axis is flipped: the vertex shader's
///   `uv.y` runs the wrong way, or the upload's two rows were written in the
///   wrong order. Caught by the top pair differing from the bottom pair.
/// * **left and right exchanged** — the U axis is flipped. Caught by the left
///   pair differing from the right pair.
/// * **top-right and bottom-left exchanged, the other two unmoved** — `u` and
///   `v` are transposed. This is the reading a fixture with a symmetric source
///   could not see at all, and the *only* two quadrants that can see it are those
///   two: a transpose leaves the diagonal alone. It is why those two colours are
///   asserted separately rather than as "the four are all present".
/// * **a channel permutation of the right answer in every quadrant** — a swap on
///   the way out. Caught by [`PROBE_TEXTURE_SAMPLE_TOP_LEFT_BYTES`]'s multiset
///   rule, which no permutation of any of the four can satisfy.
/// * **the clear, in every quadrant** — the draw produced no fragments at all.
///   Caught by [`PROBE_TEXTURE_SAMPLE_CLEAR_BYTES`] being none of the four, and
///   named separately so the failure says "nothing was drawn" rather than "the
///   wrong colour".
/// * **a gradient rather than four flats** — the sampler filtered. Caught by the
///   quadrant tallies requiring *every* texel of a quadrant to match, not a
///   majority.
///
/// The rest is [`probe_sampled_quad_pipeline_desc`] — the shape
/// [`probe_first_instance_pipeline_desc`] settled on, and the state group AK
/// draws its own quad through, so the two probes differ in their source's format
/// and in nothing else.
#[must_use]
pub const fn probe_texture_sample_pipeline_desc() -> GraphicsPipelineDesc<'static> {
    probe_sampled_quad_pipeline_desc(
        "crcbl-webgpu texture-sample pipeline",
        PROBE_TEXTURE_SAMPLE_PIPELINE_LAYOUT,
        PROBE_TEXTURE_SAMPLE_SHADER_MODULE,
    )
}

/// The target a sampling probe draws into, at [`PROBE_TEXTURE_SAMPLE_SIZE`].
///
/// **Shared by the two sampling probes rather than written twice.** Groups AJ
/// and AK differ in the *source* they sample — one `Rgba8Unorm`, one
/// `Bc1RgbaUnorm` — and in nothing on the target side: both read back one block
/// of the same size and divide it into the same four quadrants, so a target that
/// differed between them would make the two quadrant walks two arithmetics
/// instead of one.
#[must_use]
pub const fn probe_sampled_quad_target_image_desc(label: &'static str) -> ImageDesc<'static> {
    ImageDesc {
        label: Some(label),
        image_type: ImageType::D2,
        extent: Extent3d::d2(PROBE_TEXTURE_SAMPLE_SIZE, PROBE_TEXTURE_SAMPLE_SIZE),
        format: Format::Rgba8Unorm,
        mip_levels: 1,
        samples: 1,
        usage: ImageUsage::COLOR_ATTACHMENT.union(ImageUsage::TRANSFER_SRC),
    }
}

/// The view of one of those targets the pass renders into — the whole image, in
/// the image's own format.
#[must_use]
pub const fn probe_sampled_quad_target_view_desc(
    label: &'static str,
    image: ImageHandle,
) -> ImageViewDesc<'static> {
    ImageViewDesc {
        label: Some(label),
        image,
        view_type: ImageViewType::D2,
        format: Format::Rgba8Unorm,
        range: ImageSubresourceRange::all(Format::Rgba8Unorm),
    }
}

/// The colour attachment a sampling pass writes — cleared to
/// [`PROBE_TEXTURE_SAMPLE_CLEAR_BYTES`] and stored, so the copy afterwards reads
/// what the draw left.
///
/// The clear is shared for [`probe_sampled_quad_target_image_desc`]'s reason,
/// and it carries a claim each probe's own colours are held to: it is the
/// reading that means *no fragment reached the target at all*, so it must be
/// none of the colours that probe expects.
/// `the_four_texture_sample_colours_survive_a_channel_swap` and
/// `the_four_bc_sample_colours_are_told_apart_where_they_sit` are what hold it.
#[must_use]
pub const fn probe_sampled_quad_color_attachment(view: ImageViewHandle) -> ColorAttachment {
    ColorAttachment {
        view,
        resolve: None,
        load: LoadOp::Clear,
        store: StoreOp::Store,
        clear: probe_texture_sample_clear_value(),
    }
}

/// The image→buffer copy that moves a sampling probe's target into its readback
/// buffer. Tightly packed, because a row of [`PROBE_TEXTURE_SAMPLE_SIZE`]
/// `Rgba8Unorm` texels is already 256 bytes.
#[must_use]
pub const fn probe_sampled_quad_readback_copy(
    buffer: BufferHandle,
    image: ImageHandle,
) -> BufferImageCopy {
    BufferImageCopy {
        buffer,
        buffer_offset: 0,
        buffer_row_length: 0,
        buffer_image_height: 0,
        image,
        image_subresource: ImageSubresourceLayers {
            aspect: ImageAspect::COLOR,
            mip: 0,
            base_layer: 0,
            layer_count: 1,
        },
        image_offset: Offset3d { x: 0, y: 0, z: 0 },
        image_extent: Extent3d::d2(PROBE_TEXTURE_SAMPLE_SIZE, PROBE_TEXTURE_SAMPLE_SIZE),
    }
}

/// The pipeline a sampling probe draws its fullscreen quad through, built
/// against `layout` and running `module`.
///
/// **The whole of the rasteriser state is shared between the two sampling
/// probes**, and deliberately: what group AK varies against group AJ is the
/// source's *format*, so every other knob being the same value from the same
/// place is what makes the comparison mean anything. See
/// [`probe_texture_sample_pipeline_desc`] for which wrong reading each quadrant
/// of the readback rules out.
///
/// [`PrimitiveTopology::TriangleList`] with counter-clockwise winding and no
/// culling — so neither triangle's winding is a second reason it could
/// disappear — no depth-stencil state, and a single-sampled `Rgba8Unorm` target.
#[must_use]
pub const fn probe_sampled_quad_pipeline_desc(
    label: &'static str,
    layout: PipelineLayoutHandle,
    module: ShaderModuleHandle,
) -> GraphicsPipelineDesc<'static> {
    GraphicsPipelineDesc {
        label: Some(label),
        layout,
        vertex: ShaderEntry {
            module,
            entry_point: "vsMain",
        },
        fragment: Some(ShaderEntry {
            module,
            entry_point: "fsMain",
        }),
        primitive: PrimitiveState {
            topology: PrimitiveTopology::TriangleList,
            front_face: FrontFace::Ccw,
            cull_mode: CullMode::None,
            polygon_mode: PolygonMode::Fill,
            depth_clamp: false,
        },
        depth_stencil: None,
        multisample: MultisampleState {
            samples: 1,
            alpha_to_coverage: false,
        },
        color_targets: &PROBE_TEXTURE_SAMPLE_COLOR_TARGETS,
    }
}

// ---------------------------------------------------------------------------
// Group AK — a BC1 block is decoded by the GPU
// ---------------------------------------------------------------------------
//
// **THE GATE THAT SHOWS A COMPRESSED TEXTURE BEING DECODED.** This crate reports
// `Features::TEXTURE_COMPRESSION_BC` to callers off the browser's
// `texture-compression-bc`, `crcbl_hal::Format` spells nine BC formats and
// `web/engine/gpu-replay.js` maps every one of them — and until this group the
// whole of that was answered by `web/tools/gpu-replay.mjs` under node, against a
// stub device that records the descriptor it is handed. **A recorded descriptor
// is not a decoded block**: the feature gate, the block-pitch conversion and the
// bytes themselves had never met a browser.
//
// WHAT IT DOES: group AJ's frame with the source swapped for a compressed one.
// The source is [`PROBE_BC_SAMPLE_SOURCE_SIZE`] texels square, which is two BC1
// blocks each way, and every block is encoded so that *every texel of it is that
// block's `color0`* — see [`probe_bc_sample_block`] for why that is the only
// reading a fixture may assert on. The same nearest sampler, the same fullscreen
// quad and the same shader as group AJ, so the four quadrants of the readback
// are the four blocks' colours.
//
// **THE OBSERVABLE IS THE SAME AS GROUP AJ'S, FROM DATA NO CPU HERE DECODED.**
// Nothing in this repository decompresses BC1: the bytes are laid out by
// [`probe_bc_sample_block`], handed to WebGPU, and what comes back is whatever
// the GPU's own decoder produced. So the quadrants are a claim about the
// hardware and the wire together — that the block reached the texture at the
// right pitch, and that its endpoint decoded to the colour that endpoint spells.
//
// **THE FEATURE GATES IT, AND BOTH BRANCHES ARE REAL.** Group AJ has no absent
// branch because sampling is core WebGPU; this one has, and SwiftShader is the
// browser that takes it — so it is the arm CI's Linux job runs. The page holds
// it to the browser's own refusal of a `bc1-rgba-unorm` texture rather than to
// nothing, which is what keeps "not supported here" from arriving as "passed".

/// Texels a BC1 block covers, each way —
/// [`Format::block_extent`](crcbl_hal::Format::block_extent) asked of the format
/// this probe uses, rather than the number restated.
pub const PROBE_BC_SAMPLE_BLOCK_TEXELS: u32 = Format::Bc1RgbaUnorm.block_extent().0;

/// Bytes one BC1 block occupies —
/// [`Format::block_size`](crcbl_hal::Format::block_size), for
/// [`PROBE_BC_SAMPLE_BLOCK_TEXELS`]'s reason.
pub const PROBE_BC_SAMPLE_BLOCK_SIZE: u32 = Format::Bc1RgbaUnorm.block_size();

/// Texels across and down the **source** image — the compressed one.
///
/// Two blocks each way, which is group AJ's two-by-two source with each of its
/// texels grown into a block. It is the smallest compressed image with a
/// quadrant to put each colour in, and the smallest whose copy is more than one
/// block row deep — which is what makes [`PROBE_BC_SAMPLE_UPLOAD_ROW_TEXELS`]
/// have to exist at all.
pub const PROBE_BC_SAMPLE_SOURCE_SIZE: u32 = PROBE_BC_SAMPLE_BLOCK_TEXELS * 2;

/// WebGPU's alignment for a `copyBufferToTexture` whose copy is more than one
/// row deep: a fixed number in the specification rather than a limit anything
/// reports, and one the seam has no padding field to satisfy any other way.
const BYTES_PER_ROW_ALIGNMENT: u32 = 256;

/// Blocks that fit in one [`BYTES_PER_ROW_ALIGNMENT`]-byte row.
///
/// Its own constant so [`PROBE_BC_SAMPLE_UPLOAD_ROW_TEXELS`] fits on one line,
/// which is not cosmetic: `js_mirror`'s parse reads a `pub const … : u32 = `
/// and its value off a single line, so a declaration rustfmt wraps is one that
/// guard cannot see — and it says so rather than skipping it.
const BC_ROW_BLOCKS: u32 = BYTES_PER_ROW_ALIGNMENT / PROBE_BC_SAMPLE_BLOCK_SIZE;

/// The **padded** row pitch of [`PROBE_BC_SAMPLE_UPLOAD_BYTES`], in texels.
///
/// # The arithmetic, because a block-compressed pitch has two conversions in it
///
/// WebGPU's `bytesPerRow` counts bytes between **block rows** and must be a
/// multiple of `BYTES_PER_ROW_ALIGNMENT` on a copy this deep. The seam — like
/// Vulkan — states `buffer_row_length` in **texels**, and
/// `web/engine/gpu-replay.js`'s `BLOCK_FOOTPRINT` is what carries it across:
/// texels ÷ block width × block bytes. So the texel figure that lands on the
/// alignment is `BYTES_PER_ROW_ALIGNMENT ÷ PROBE_BC_SAMPLE_BLOCK_SIZE ×
/// PROBE_BC_SAMPLE_BLOCK_TEXELS`, and the row it names is far wider than the
/// image — the rest is padding the copy never reads.
///
/// A tight row here would be two blocks, which is the one thing WebGPU will not
/// accept from a copy two block rows deep. `0` — the seam's "tightly packed" —
/// would produce exactly that, which is why this copy names its pitch and group
/// AJ's readback copy does not.
///
/// `the_bc_sample_upload_row_is_a_legal_bytes_per_row` is what holds all of that
/// to the number.
pub const PROBE_BC_SAMPLE_UPLOAD_ROW_TEXELS: u32 = BC_ROW_BLOCKS * PROBE_BC_SAMPLE_BLOCK_TEXELS;

/// Bytes one padded block row of [`PROBE_BC_SAMPLE_UPLOAD_BYTES`] occupies —
/// [`PROBE_BC_SAMPLE_UPLOAD_ROW_TEXELS`] put through the conversion its own
/// documentation describes, which is [`BYTES_PER_ROW_ALIGNMENT`] by
/// construction.
const BC_SAMPLE_UPLOAD_ROW_BYTES: usize = PROBE_BC_SAMPLE_UPLOAD_ROW_TEXELS as usize
    / PROBE_BC_SAMPLE_BLOCK_TEXELS as usize
    * PROBE_BC_SAMPLE_BLOCK_SIZE as usize;

/// The `color1` every block of [`PROBE_BC_SAMPLE_UPLOAD_BYTES`] carries.
///
/// **Zero, and nothing ever reads it.** A BC1 block is in four-colour *opaque*
/// mode exactly when `color0 > color1` compared as unsigned 16-bit, and in
/// three-colour-plus-transparent mode otherwise; zero is the smallest value a
/// `u16` has, so every `color0` this probe uses is strictly greater than it and
/// every block is opaque. Every index in every block is `0`, so the palette
/// entry this names is never selected — it is chosen to settle the *mode*, not
/// to be seen.
///
/// **Its distance from `color0` would matter if the endpoints were mid-tones,
/// and it is why they are not.** D3D's error bound grows with
/// `|endpoint_0 - endpoint_1|`, so a black `color1` is the worst case for a
/// mid-tone fixture; [`PROBE_BC_SAMPLE_TOP_LEFT_565`] explains why this one is
/// exempt from that bound entirely rather than merely inside it.
pub const PROBE_BC_SAMPLE_COLOR1: u16 = 0;

/// The `color0` of the block the **top-left** quadrant of the target samples,
/// in RGB565 — opaque red.
///
/// # Why these four colours, and not four prettier mid-tones
///
/// **Every channel of every one of them is either fully off or fully on**, so
/// the four are corners of the RGB cube rather than the mid-tones group AJ
/// chose. That looks like a worse fixture and is the only defensible one, for a
/// reason that took two specifications to establish and must not be undone by a
/// later reader reaching for nicer colours:
///
/// * **There is no single decoded value for a mid-tone BC1 endpoint.** The
///   Khronos Data Format Specification 1.3 §18.1 — the text Vulkan and WebGPU
///   inherit, and WebGPU defers to it so completely that it never defines the
///   decode itself — gives `R = color^15..11 / 31`, `G = color^10..5 / 63`,
///   `B = color^4..0 / 31`, an exact rational. Direct3D 11.3's functional
///   specification §19.5.3 gives bit replication (`UNORMPromote`, MSB
///   extension) instead. The two disagree by one UNORM8 step at 5-bit values
///   `3, 7, 24, 28` and 6-bit values `11..=15, 48..=52`, and §19.5.2 licenses
///   *both*: an implementation "may optionally promote **or** do
///   round-to-nearest division".
/// * **The endpoints are not privileged.** §19.5.2's tolerance —
///   `absolute_error + 0.03 × MAX(|endpoint_0 - endpoint_1|, …)` — is stated
///   "for all channels of all texels", with no carve-out for the two palette
///   entries that are the endpoints. Only BC6H and BC7 are required to be bit
///   accurate. So "assert on the endpoint texels and avoid the interpolants" is
///   *not* on its own enough to make an exact comparison legal.
/// * **What is exact is named, and it is the only thing that is.** §19.5.2 ends
///   "Values that the reference decodes to 0.0, 1.0 or -1.0 must always be
///   exact." A channel of `0` or of full scale decodes to exactly `0.0` or
///   `1.0`, which is also the only place the Khronos rational and bit
///   replication agree — `0/31 = 0/255` and `31/31 = 255/255`. One guarantee
///   from the specification, not two implementations that happen to concur.
///
/// So the assertion these support is exact **because the specification says so**
/// rather than because the hardware here obliges, and
/// `the_four_bc_sample_colours_are_exact_on_every_decoder` is what holds them to
/// it — by doing both expansions independently and requiring them to agree.
///
/// # What that costs, and what replaces it
///
/// Cube corners cannot satisfy [`PROBE_TEXTURE_SAMPLE_TOP_LEFT_BYTES`]'s
/// multiset rule: red has two channels alike, so a swap of those two leaves it
/// unchanged. The discrimination is recovered **positionally** instead — no
/// channel permutation carries this ordered four onto itself, and a channel
/// stuck at either rail changes at least one quadrant — which
/// `the_four_bc_sample_colours_are_told_apart_where_they_sit` holds and which is
/// what the quadrant-by-quadrant comparison actually needs.
///
/// **The alpha rule cannot be recovered at all, and this is where that is
/// said.** A four-colour BC1 block is opaque: every texel decodes with alpha
/// `1.0`, so these four cannot carry four distinct alphas and **an alpha dropped
/// between the source and the readback is invisible to this group**. Group AJ is
/// where that failure is caught, on a source whose alphas can differ. Nothing
/// here should be read as checking it. The clear keeps an alpha below full so
/// that "nothing was drawn" is still its own reading.
pub const PROBE_BC_SAMPLE_TOP_LEFT_565: u16 = 0xF800;

/// The `color0` of the **top-right** quadrant's block — opaque green. See
/// [`PROBE_BC_SAMPLE_TOP_LEFT_565`] for why the four are cube corners.
pub const PROBE_BC_SAMPLE_TOP_RIGHT_565: u16 = 0x07E0;

/// The `color0` of the **bottom-left** quadrant's block — opaque blue. See
/// [`PROBE_BC_SAMPLE_TOP_LEFT_565`].
pub const PROBE_BC_SAMPLE_BOTTOM_LEFT_565: u16 = 0x001F;

/// The `color0` of the **bottom-right** quadrant's block — opaque yellow, the
/// one of the four that lights two channels at once. See
/// [`PROBE_BC_SAMPLE_TOP_LEFT_565`].
pub const PROBE_BC_SAMPLE_BOTTOM_RIGHT_565: u16 = 0xFFE0;

/// The texel the **top-left** quadrant of the target must come back as:
/// [`PROBE_BC_SAMPLE_TOP_LEFT_565`] decoded, opaque.
///
/// Written out rather than computed here **because the thing under test is a
/// decoder's expansion of that endpoint**, and a constant derived by this
/// crate's own arithmetic would agree with this crate's own arithmetic whatever
/// either of them said. The test named on [`PROBE_BC_SAMPLE_TOP_LEFT_565`] does
/// both specifications' expansions independently and holds all three together.
pub const PROBE_BC_SAMPLE_TOP_LEFT_BYTES: [u8; 4] = [255, 0, 0, 255];

/// The texel the **top-right** quadrant must come back as. See
/// [`PROBE_BC_SAMPLE_TOP_LEFT_BYTES`].
pub const PROBE_BC_SAMPLE_TOP_RIGHT_BYTES: [u8; 4] = [0, 255, 0, 255];

/// The texel the **bottom-left** quadrant must come back as. See
/// [`PROBE_BC_SAMPLE_TOP_LEFT_BYTES`].
pub const PROBE_BC_SAMPLE_BOTTOM_LEFT_BYTES: [u8; 4] = [0, 0, 255, 255];

/// The texel the **bottom-right** quadrant must come back as. See
/// [`PROBE_BC_SAMPLE_TOP_LEFT_BYTES`].
pub const PROBE_BC_SAMPLE_BOTTOM_RIGHT_BYTES: [u8; 4] = [255, 255, 0, 255];

/// One BC1 block whose every texel is `color0`.
///
/// # The block, transcribed from the format's own definition
///
/// The Khronos Data Format Specification 1.3 §18.1 lays a `bc1-rgba-unorm`
/// block out as [`PROBE_BC_SAMPLE_BLOCK_SIZE`] bytes covering
/// [`PROBE_BC_SAMPLE_BLOCK_TEXELS`] texels each way, "in order of increasing
/// address":
///
/// * bytes 0–1 are `color0`, a `u16` **little-endian** in RGB565 — the
///   specification spells it `color_0 = c0_lo + c0_hi × 256`;
/// * bytes 2–3 are `color1`, likewise — [`PROBE_BC_SAMPLE_COLOR1`] here;
/// * bytes 4–7 are sixteen two-bit indices, `code(x, y) = bits[2 × (4y + x) + 1
///   … 2 × (4y + x) + 0]`, where `bits[0]` is the least significant bit — so the
///   indices run row-major with texel `(0, 0)` in the **low** two bits of byte
///   4.
///
/// **Every index is zero**, so every texel selects palette entry 0, which is
/// `color0` decoded. That, plus [`PROBE_BC_SAMPLE_TOP_LEFT_565`]'s choice of
/// endpoints, is what makes the readback comparable byte for byte: the two
/// interpolated entries a four-colour block also carries are not exact under
/// either specification, so a fixture that used one would be asserting on a
/// value nothing pins and would fail on a conforming GPU.
///
/// `the_bc_sample_blocks_select_only_their_endpoint` is what holds the bytes to
/// that.
#[must_use]
pub const fn probe_bc_sample_block(color0: u16) -> [u8; PROBE_BC_SAMPLE_BLOCK_SIZE as usize] {
    let [color0_lo, color0_hi] = color0.to_le_bytes();
    let [color1_lo, color1_hi] = PROBE_BC_SAMPLE_COLOR1.to_le_bytes();
    [color0_lo, color0_hi, color1_lo, color1_hi, 0, 0, 0, 0]
}

/// The upload buffer's contents: the four blocks laid out the way
/// `copyBufferToTexture` reads them, with the padding
/// [`PROBE_BC_SAMPLE_UPLOAD_ROW_TEXELS`] requires between the two block rows.
///
/// Built rather than written out, because almost all of these bytes are padding
/// the copy never reads. The two blocks of the top block row sit at the start;
/// the two of the bottom row sit one padded row in. Two padded rows long, which
/// is `rowsPerImage × bytesPerRow` and so comfortably past the
/// `(rows - 1) × bytesPerRow + last row` a copy of this shape actually needs.
///
/// `the_bc_sample_upload_places_each_block_in_its_own_quadrant` is what holds
/// the layout to the four endpoints.
pub const PROBE_BC_SAMPLE_UPLOAD_BYTES: [u8; BC_SAMPLE_UPLOAD_ROW_BYTES * 2] = {
    let mut bytes = [0u8; BC_SAMPLE_UPLOAD_ROW_BYTES * 2];
    let stride = PROBE_BC_SAMPLE_BLOCK_SIZE as usize;
    let blocks = [
        (0, probe_bc_sample_block(PROBE_BC_SAMPLE_TOP_LEFT_565)),
        (stride, probe_bc_sample_block(PROBE_BC_SAMPLE_TOP_RIGHT_565)),
        (
            BC_SAMPLE_UPLOAD_ROW_BYTES,
            probe_bc_sample_block(PROBE_BC_SAMPLE_BOTTOM_LEFT_565),
        ),
        (
            BC_SAMPLE_UPLOAD_ROW_BYTES + stride,
            probe_bc_sample_block(PROBE_BC_SAMPLE_BOTTOM_RIGHT_565),
        ),
    ];
    let mut at = 0;
    while at < blocks.len() {
        let (offset, encoded) = blocks[at];
        let mut byte = 0;
        while byte < encoded.len() {
            bytes[offset + byte] = encoded[byte];
            byte += 1;
        }
        at += 1;
    }
    bytes
};

/// The queue the BC probe names in its command encoder. `17 << 32`.
pub const PROBE_BC_SAMPLE_QUEUE: QueueHandle = probe_handle(17 << 32);

/// The command buffer the BC probe finishes its encoder into. `17 << 32`.
pub const PROBE_BC_SAMPLE_COMMAND_BUFFER: CommandBufferHandle = probe_handle(17 << 32);

/// The in-flight readback the BC probe requests and polls. `17 << 32`.
pub const PROBE_BC_SAMPLE_READBACK: ReadbackHandle = probe_handle(17 << 32);

/// The compressed image the blocks are uploaded into and the shader samples.
/// `17 << 32`, index `0`.
pub const PROBE_BC_SAMPLE_SOURCE_IMAGE: ImageHandle = probe_handle(17 << 32);

/// The image the pass draws into and the copy reads back. `17 << 32`, index `1`.
pub const PROBE_BC_SAMPLE_TARGET_IMAGE: ImageHandle = probe_handle((17 << 32) | 1);

/// The source image's descriptor — [`Format::Bc1RgbaUnorm`], with
/// [`ImageUsage::SAMPLED`] so a bind group can name a view of it and
/// [`ImageUsage::TRANSFER_DST`] so the upload copy can fill it.
///
/// **No [`ImageUsage::COLOR_ATTACHMENT`], and that is not an omission**: a
/// compressed format is one nothing renders to, and asking for it would be
/// refused by the browser for a reason that has nothing to do with this probe.
///
/// One mip level, which is also what keeps the extent legal: WebGPU refuses to
/// *create* a compressed texture whose size is not a whole number of blocks, and
/// halving [`PROBE_BC_SAMPLE_SOURCE_SIZE`] would reach one that is not.
pub const PROBE_BC_SAMPLE_SOURCE_IMAGE_DESC: ImageDesc<'static> = ImageDesc {
    label: Some("crcbl-webgpu bc-sample source image"),
    image_type: ImageType::D2,
    extent: Extent3d::d2(PROBE_BC_SAMPLE_SOURCE_SIZE, PROBE_BC_SAMPLE_SOURCE_SIZE),
    format: Format::Bc1RgbaUnorm,
    mip_levels: 1,
    samples: 1,
    usage: ImageUsage::TRANSFER_DST.union(ImageUsage::SAMPLED),
};

/// The target's descriptor — group AJ's target, from the same place.
pub const PROBE_BC_SAMPLE_TARGET_IMAGE_DESC: ImageDesc<'static> =
    probe_sampled_quad_target_image_desc("crcbl-webgpu bc-sample target image");

/// The view of the compressed source the bind group binds. `17 << 32`, index
/// `0`.
pub const PROBE_BC_SAMPLE_SOURCE_VIEW: ImageViewHandle = probe_handle(17 << 32);

/// The view of the target the pass renders into. `17 << 32`, index `1`.
pub const PROBE_BC_SAMPLE_TARGET_VIEW: ImageViewHandle = probe_handle((17 << 32) | 1);

/// The source view's descriptor — the whole image, in the image's own
/// compressed format. A view that reinterpreted it as an uncompressed one would
/// be refused, and WGSL samples it as a `texture_2d<f32>` either way.
pub const PROBE_BC_SAMPLE_SOURCE_VIEW_DESC: ImageViewDesc<'static> = ImageViewDesc {
    label: Some("crcbl-webgpu bc-sample source view"),
    image: PROBE_BC_SAMPLE_SOURCE_IMAGE,
    view_type: ImageViewType::D2,
    format: Format::Bc1RgbaUnorm,
    range: ImageSubresourceRange::all(Format::Bc1RgbaUnorm),
};

/// The target view's descriptor.
pub const PROBE_BC_SAMPLE_TARGET_VIEW_DESC: ImageViewDesc<'static> =
    probe_sampled_quad_target_view_desc(
        "crcbl-webgpu bc-sample target view",
        PROBE_BC_SAMPLE_TARGET_IMAGE,
    );

/// The buffer `write_buffer` fills with [`PROBE_BC_SAMPLE_UPLOAD_BYTES`] and the
/// upload copy reads out of. `17 << 32`, index `0`.
pub const PROBE_BC_SAMPLE_UPLOAD_BUFFER: BufferHandle = probe_handle(17 << 32);

/// The upload buffer — [`probe_texture_sample_upload_buffer_desc`]'s shape, at
/// this probe's own size.
#[must_use]
pub const fn probe_bc_sample_upload_buffer_desc() -> BufferDesc<'static> {
    BufferDesc {
        label: Some("crcbl-webgpu bc-sample upload buffer"),
        size: PROBE_BC_SAMPLE_UPLOAD_BYTES.len() as u64,
        usage: BufferUsage::TRANSFER_SRC.union(BufferUsage::TRANSFER_DST),
        memory: MemoryLocation::DeviceLocal,
    }
}

/// The buffer the target is copied into and read back from. `17 << 32`, index
/// `1`.
pub const PROBE_BC_SAMPLE_BUFFER: BufferHandle = probe_handle((17 << 32) | 1);

/// The readback buffer's descriptor — one block of
/// [`PROBE_TEXTURE_SAMPLE_BLOCK_BYTES`], because the target it reads is group
/// AJ's target.
#[must_use]
pub const fn probe_bc_sample_buffer_desc() -> BufferDesc<'static> {
    BufferDesc {
        label: Some("crcbl-webgpu bc-sample buffer"),
        size: PROBE_TEXTURE_SAMPLE_BLOCK_BYTES,
        usage: BufferUsage::TRANSFER_DST,
        memory: MemoryLocation::HostReadback,
    }
}

/// The sampler the bind group binds. `17 << 32`.
///
/// Its descriptor is [`PROBE_TEXTURE_SAMPLE_SAMPLER_DESC`] — the same nearest,
/// clamped, non-comparison sampler group AJ samples through, and for exactly
/// that documentation's reasons. A linear filter here would blend across the
/// block boundary and hand back gradients no byte comparison could name.
pub const PROBE_BC_SAMPLE_SAMPLER: SamplerHandle = probe_handle(17 << 32);

/// The bind-group layout handle the pipeline layout is built from. `17 << 32`.
pub const PROBE_BC_SAMPLE_BIND_GROUP_LAYOUT: BindGroupLayoutHandle = probe_handle(17 << 32);

/// The layout the BC bind group conforms to —
/// [`PROBE_TEXTURE_SAMPLE_LAYOUT_ENTRIES`], because the shader is group AJ's
/// shader and declares the same two slots.
///
/// [`SampleType::Float`] is right for a BC1 view: a compressed colour format is
/// filterable float on this seam and in WebGPU alike, so nothing about the
/// binding changes when the source does.
pub const PROBE_BC_SAMPLE_BIND_GROUP_LAYOUT_DESC: BindGroupLayoutDesc<'static> =
    BindGroupLayoutDesc {
        label: Some("crcbl-webgpu bc-sample layout"),
        entries: &PROBE_TEXTURE_SAMPLE_LAYOUT_ENTRIES,
    };

/// The bind group the pass binds. `17 << 32`.
pub const PROBE_BC_SAMPLE_BIND_GROUP: BindGroupHandle = probe_handle(17 << 32);

/// What the bind group binds: the compressed source's view, then the sampler.
pub const PROBE_BC_SAMPLE_BIND_GROUP_ENTRIES: [BindGroupEntry; 2] = [
    BindGroupEntry {
        binding: 0,
        array_index: 0,
        resource: BindingResource::ImageView(PROBE_BC_SAMPLE_SOURCE_VIEW),
    },
    BindGroupEntry {
        binding: 1,
        array_index: 0,
        resource: BindingResource::Sampler(PROBE_BC_SAMPLE_SAMPLER),
    },
];

/// The bind group's descriptor.
pub const PROBE_BC_SAMPLE_BIND_GROUP_DESC: BindGroupDesc<'static> = BindGroupDesc {
    label: Some("crcbl-webgpu bc-sample bind group"),
    layout: PROBE_BC_SAMPLE_BIND_GROUP_LAYOUT,
    entries: &PROBE_BC_SAMPLE_BIND_GROUP_ENTRIES,
    variable_count: None,
};

/// The buffer→image copy that puts the four blocks into the compressed source.
///
/// `buffer_row_length` is [`PROBE_BC_SAMPLE_UPLOAD_ROW_TEXELS`] and not `0` for
/// that constant's documented reason, and it is in **texels** —
/// `web/engine/gpu-replay.js` converts it through the block extent on the way to
/// WebGPU's `bytesPerRow`. `image_extent` is in texels too and takes **no**
/// conversion: dividing it as well would shrink this copy to a quarter of the
/// image it names, which is the same trap in the opposite direction.
/// `buffer_image_height` stays `0`, which is the copy's own height and carries
/// no alignment rule.
#[must_use]
pub const fn probe_bc_sample_upload_copy() -> BufferImageCopy {
    BufferImageCopy {
        buffer: PROBE_BC_SAMPLE_UPLOAD_BUFFER,
        buffer_offset: 0,
        buffer_row_length: PROBE_BC_SAMPLE_UPLOAD_ROW_TEXELS,
        buffer_image_height: 0,
        image: PROBE_BC_SAMPLE_SOURCE_IMAGE,
        image_subresource: ImageSubresourceLayers {
            aspect: ImageAspect::COLOR,
            mip: 0,
            base_layer: 0,
            layer_count: 1,
        },
        image_offset: Offset3d { x: 0, y: 0, z: 0 },
        image_extent: Extent3d::d2(PROBE_BC_SAMPLE_SOURCE_SIZE, PROBE_BC_SAMPLE_SOURCE_SIZE),
    }
}

/// The shader-module handle the BC pipeline names. `17 << 32`.
///
/// Its descriptor is [`PROBE_TEXTURE_SAMPLE_SHADER_MODULE_DESC`]: **the same
/// WGSL**, because a compressed texture is sampled through a `texture_2d<f32>`
/// exactly as an uncompressed one is. A second copy of the shader would be a
/// second place for the V flip to be wrong in.
pub const PROBE_BC_SAMPLE_SHADER_MODULE: ShaderModuleHandle = probe_handle(17 << 32);

/// The pipeline-layout handle the BC pipeline is built against. `17 << 32`.
pub const PROBE_BC_SAMPLE_PIPELINE_LAYOUT: PipelineLayoutHandle = probe_handle(17 << 32);

/// The one set the BC pipeline layout names.
pub const PROBE_BC_SAMPLE_SET_LAYOUTS: [BindGroupLayoutHandle; 1] =
    [PROBE_BC_SAMPLE_BIND_GROUP_LAYOUT];

/// The pipeline layout the BC probe's frame creates.
pub const PROBE_BC_SAMPLE_PIPELINE_LAYOUT_DESC: PipelineLayoutDesc<'static> = PipelineLayoutDesc {
    label: Some("crcbl-webgpu bc-sample pipeline layout"),
    bind_group_layouts: &PROBE_BC_SAMPLE_SET_LAYOUTS,
    push_constants: None,
};

/// The pipeline handle the pass binds. `17 << 32`.
pub const PROBE_BC_SAMPLE_PIPELINE: GraphicsPipelineHandle = probe_handle(17 << 32);

/// The pipeline the BC pass draws its quad through — group AJ's rasteriser
/// state, on this probe's layout and module.
///
/// The readings [`probe_texture_sample_pipeline_desc`] enumerates all apply
/// here, and this probe adds one of its own: **a quadrant holding a colour near
/// but not equal to the one expected** is a decoder that produced an
/// interpolated palette entry rather than the endpoint, or a block read at the
/// wrong offset so that a neighbouring endpoint was selected. It is caught by
/// the comparison being exact, byte for byte, over every texel of a quadrant —
/// which [`PROBE_BC_SAMPLE_TOP_LEFT_565`] is what makes legal.
#[must_use]
pub const fn probe_bc_sample_pipeline_desc() -> GraphicsPipelineDesc<'static> {
    probe_sampled_quad_pipeline_desc(
        "crcbl-webgpu bc-sample pipeline",
        PROBE_BC_SAMPLE_PIPELINE_LAYOUT,
        PROBE_BC_SAMPLE_SHADER_MODULE,
    )
}

/// State of a readback-shaped probe, from the setup frame through the poll
/// protocol to the bytes or the reason it stopped.
///
/// Shared by every probe whose setup frame ends in `request_readback` and is
/// answered by [`Reply::ReadbackReady`], [`Reply::ReadbackPending`], or
/// [`Reply::ReadbackFailed`]. Unlike [`SurfaceCapsProbe`], whose one query has
/// one answer, a readback is polled across frames: the setup frame requests,
/// and each frame after it polls until the browser's `mapAsync` has resolved.
///
/// **Not [`Eq`]**, because [`Ready`](Self::Ready) holds the bytes.
#[derive(Clone, Debug, Default, PartialEq)]
enum ReadbackState {
    /// Nothing has been asked, or the channel had no room.
    #[default]
    Unasked,
    /// The setup frame is on the stream; no poll is out yet.
    Requested,
    /// A poll is on the stream and its answer has not arrived.
    Waiting {
        /// Sequence of the [`PollReadback`](crate::Command::PollReadback), which
        /// the reply will name.
        sequence: u64,
    },
    /// The last poll answered pending; the map has not resolved, so the next
    /// frame polls again.
    Pending,
    /// The bytes are in.
    Ready {
        /// The bytes read back.
        bytes: Vec<u8>,
    },
    /// The browser refused the readback, and said why.
    ///
    /// A settled state rather than a step: a readback is answered exactly once,
    /// so there is nothing left for a later frame to poll for.
    Failed {
        /// What the browser or the replayer said, as
        /// [`Reply::ReadbackFailed`] carried it.
        reason: String,
    },
    /// The reply buffer did not decode on the last drain, and said why.
    Undecodable {
        /// The [`DecodeError`](crate::DecodeError) formatted as a string.
        reason: String,
    },
}

impl ReadbackState {
    /// The sequence this is waiting on, or `None` if it is not waiting.
    const fn sequence(&self) -> Option<u64> {
        match self {
            Self::Waiting { sequence } => Some(*sequence),
            _ => None,
        }
    }

    /// Take this probe's answer out of a drained frame's replies, if it is
    /// there.
    ///
    /// `true` when this call settled or advanced the probe. A
    /// [`Reply::ReadbackReady`] makes it [`Ready`](Self::Ready); a
    /// [`Reply::ReadbackPending`] drops it back to [`Pending`](Self::Pending)
    /// so the next frame re-polls. Everything not naming this probe's sequence
    /// is left alone, exactly as [`SurfaceCapsProbe::absorb`] leaves the other
    /// probes' answers.
    fn absorb(&mut self, replies: &[(u64, Reply)]) -> bool {
        let Some(waiting) = self.sequence() else {
            return false;
        };
        let Some((_, reply)) = replies.iter().find(|(sequence, _)| *sequence == waiting) else {
            return false;
        };
        *self = match reply {
            Reply::ReadbackReady { data, .. } => Self::Ready {
                bytes: data.clone(),
            },
            Reply::ReadbackPending { .. } => Self::Pending,
            Reply::ReadbackFailed { reason, .. } => Self::Failed {
                reason: reason.clone(),
            },
            // A reply of another shape naming this sequence is a replayer bug,
            // and it settles rather than waits: the sequence is answered and a
            // second answer is refused, so nothing else is coming. Reported as a
            // pending that will never advance is worse than an honest stop, so
            // drop to `Requested` to re-issue — but that would loop. Instead
            // leave it `Pending`, which the gate's deadline catches.
            _ => Self::Pending,
        };
        true
    }

    /// Whether a poll can be encoded from this state.
    const fn can_poll(&self) -> bool {
        matches!(self, Self::Requested | Self::Pending)
    }

    /// The bytes the readback came back with, or an empty slice if it has not.
    fn bytes(&self) -> &[u8] {
        match self {
            Self::Ready { bytes } => bytes,
            _ => &[],
        }
    }

    /// Why the probe stopped, or an empty string if it has not failed or hit a
    /// decode error.
    fn reason(&self) -> &str {
        match self {
            Self::Failed { reason } | Self::Undecodable { reason } => reason,
            _ => "",
        }
    }
}

/// State of a feature-gated readback probe: either a [`ReadbackState`] or
/// [`Unsupported`](Self::Unsupported) when the opened device withheld the
/// feature or limit the fixture needs.
///
/// **Not [`Eq`]**, because [`Active`](Self::Active) may hold the bytes.
#[derive(Clone, Debug, PartialEq)]
enum GatedReadbackState {
    /// The probe is running (or unasked) through the shared readback state
    /// machine.
    Active(ReadbackState),
    /// The opened device withheld the feature or limit this fixture needs, so
    /// nothing was encoded and nothing will be.
    Unsupported,
}

impl Default for GatedReadbackState {
    fn default() -> Self {
        Self::Active(ReadbackState::Unasked)
    }
}

impl GatedReadbackState {
    /// Take this probe's answer out of a drained frame's replies, if it is
    /// active and waiting on one.
    fn absorb(&mut self, replies: &[(u64, Reply)]) -> bool {
        match self {
            Self::Active(state) => state.absorb(replies),
            Self::Unsupported => false,
        }
    }

    /// Whether a poll can be encoded from this state.
    const fn can_poll(&self) -> bool {
        match self {
            Self::Active(state) => state.can_poll(),
            Self::Unsupported => false,
        }
    }

    /// The bytes the readback came back with, or an empty slice if it has not.
    fn bytes(&self) -> &[u8] {
        match self {
            Self::Active(state) => state.bytes(),
            Self::Unsupported => &[],
        }
    }

    /// Why the probe stopped, or an empty string if it has not failed or hit a
    /// decode error.
    fn reason(&self) -> &str {
        match self {
            Self::Active(state) => state.reason(),
            Self::Unsupported => "",
        }
    }
}

// ---------------------------------------------------------------------------
// The parity report
// ---------------------------------------------------------------------------

/// The last run of the parity report: what every capability answered, and every
/// answer that disagrees with [`DIVERGENCES`](crcbl_hal::DIVERGENCES).
///
/// **The browser counterpart of `the_parity_report_matches_the_reviewed_divergence_list`**
/// in `crates/crcbl/tests/hal_seam_e2e.rs`. That test is a native binary and
/// this backend runs in a browser, so every [`Support`](crcbl_hal::Support) answer
/// [`WebGpuDevice`] gives is a declaration nothing
/// holds it to — the browser gate's other groups drive the writer and the
/// replayer and never construct a [`Device`] at all. This is
/// what constructs one and reads its whole matrix.
#[derive(Debug)]
struct ParityReport {
    /// One of the `PARITY_*` codes.
    state: u32,
    /// How many capabilities were walked — [`Capability::ALL`]'s length once the
    /// report has run, and `0` when it has not. The vacuity guard: a report that
    /// walked nothing agrees with everything.
    checked: u32,
    /// How many of those were **settled** — every verdict except
    /// [`ParityVerdict::UnprovableHere`], which is a device that withheld the
    /// gate and so a run that learnt nothing. See [`Probe::run_parity`] for why
    /// the two differ here and not in the native suite.
    held: u32,
    /// The whole matrix, one `Capability=verdict` token per capability separated
    /// by spaces, so a CI log carries the report on one line rather than only the
    /// verdict.
    report: String,
    /// The disagreements, one per line, in [`Capability::ALL`] order. Empty when
    /// [`state`](Self::state) is [`PARITY_MATCHED`].
    failures: String,
}

impl ParityReport {
    /// A report nothing has run yet.
    const fn new() -> Self {
        Self {
            state: PARITY_UNASKED,
            checked: 0,
            held: 0,
            report: String::new(),
            failures: String::new(),
        }
    }
}

thread_local! {
    /// The probe's own channel and its state. Thread-local for
    /// [`crate::web`]'s reason: whichever thread the engine runs on is the one
    /// the shim calls.
    static PROBE: RefCell<Probe> = const { RefCell::new(Probe::new()) };
}

/// The channel the probe installed, the two calls it is waiting on, and the
/// last thing each has to say.
#[derive(Debug)]
struct Probe {
    /// Held for as long as the probe exists, because
    /// [`install`] keeps only a [`Weak`](std::rc::Weak):
    /// dropping this is what puts every transport export back to `0`.
    channel: Option<Rc<StreamChannel>>,
    state: AdapterProbe,
    /// The adapter's name, the reason there is none, or a decode error.
    text: String,
    device: DeviceProbe,
    /// Why no device opened, or a decode error. Its own string rather than a
    /// share of [`text`](Self::text): the probes settle at different times and
    /// each export reads the text belonging to its own `state` call, so one
    /// buffer would mean whichever ran last.
    reason: String,
    caps: SurfaceCapsProbe,
    /// Why the capability query answered nothing, or a decode error. Its own
    /// string for [`reason`](Self::reason)'s reason.
    caps_reason: String,
    readback: ReadbackState,
    draw: ReadbackState,
    compute: ReadbackState,
    dispatch_indirect: ReadbackState,
    copychain: ReadbackState,
    fill: ReadbackState,
    present: ReadbackState,
    reconfig: ReadbackState,
    indirect: ReadbackState,
    depth: ReadbackState,
    stencil: ReadbackState,
    msaa: GatedReadbackState,
    occlusion: ReadbackState,
    /// The direct-read half of the same exercise — see [`OcclusionValuesProbe`].
    /// It has no reason of its own: a decode error is one channel's, and
    /// [`occlusion`](Self::occlusion) is where it is reported.
    occlusion_values: OcclusionValuesProbe,
    /// A pass's two timestamps — see [`TimestampProbe`]. No reason of its own,
    /// for [`occlusion_values`](Self::occlusion_values)'s reason.
    timestamp: TimestampProbe,
    clamp: GatedReadbackState,
    first_instance: GatedReadbackState,
    texture_sample: ReadbackState,
    bc_sample: GatedReadbackState,
    /// A run of timed passes — see [`PassSpanProbe`]. No reason of its own, for
    /// [`occlusion_values`](Self::occlusion_values)'s reason.
    pass_span: PassSpanProbe,
    /// The last run of the parity report. Nothing on the channel feeds it — see
    /// [`run_parity`](Self::run_parity).
    parity: ParityReport,
}

impl Probe {
    const fn new() -> Self {
        Self {
            channel: None,
            state: AdapterProbe::Unasked,
            text: String::new(),
            device: DeviceProbe::Unasked,
            reason: String::new(),
            caps: SurfaceCapsProbe::Unasked,
            caps_reason: String::new(),
            readback: ReadbackState::Unasked,
            draw: ReadbackState::Unasked,
            compute: ReadbackState::Unasked,
            dispatch_indirect: ReadbackState::Unasked,
            copychain: ReadbackState::Unasked,
            fill: ReadbackState::Unasked,
            present: ReadbackState::Unasked,
            reconfig: ReadbackState::Unasked,
            indirect: ReadbackState::Unasked,
            depth: ReadbackState::Unasked,
            stencil: ReadbackState::Unasked,
            msaa: GatedReadbackState::Active(ReadbackState::Unasked),
            occlusion: ReadbackState::Unasked,
            occlusion_values: OcclusionValuesProbe::Unasked,
            timestamp: TimestampProbe::Unasked,
            clamp: GatedReadbackState::Active(ReadbackState::Unasked),
            first_instance: GatedReadbackState::Active(ReadbackState::Unasked),
            texture_sample: ReadbackState::Unasked,
            bc_sample: GatedReadbackState::Active(ReadbackState::Unasked),
            pass_span: PassSpanProbe::Unasked,
            parity: ParityReport::new(),
        }
    }

    /// Install a channel if this probe has none, and hand it back.
    ///
    /// `None` when a channel is already installed by something that is not this
    /// probe — which is the engine having grown a real backend, and the point at
    /// which this module should be deleted rather than made to share.
    fn channel(&mut self) -> Option<&Rc<StreamChannel>> {
        if self.channel.is_none() {
            let channel = Rc::new(StreamChannel::new());
            if !install(&channel) {
                return None;
            }
            self.channel = Some(channel);
        }
        self.channel.as_ref()
    }

    /// Drain what JS has committed and hand **every** probe its answer.
    ///
    /// The error, if the buffer would not decode, for the caller to report as
    /// its own probe's `*_UNDECODABLE`. One drain for all of them because there
    /// is one buffer: absorbing into only the probe that asked would drop the
    /// others' answers, and a dropped reply is a command that waits for ever.
    fn drain(&mut self) -> Option<crate::DecodeError> {
        let channel = self.channel.as_ref()?;
        // `None` is the inbox being borrowed, which nothing here can cause; it
        // reads as "no replies this frame", which is also what an ordinary
        // frame answers.
        match channel.drain_replies() {
            Some(Ok(replies)) => {
                self.state.absorb(&replies);
                self.device.absorb(&replies);
                self.caps.absorb(&replies);
                self.readback.absorb(&replies);
                self.draw.absorb(&replies);
                self.compute.absorb(&replies);
                self.dispatch_indirect.absorb(&replies);
                self.copychain.absorb(&replies);
                self.fill.absorb(&replies);
                self.present.absorb(&replies);
                self.reconfig.absorb(&replies);
                self.indirect.absorb(&replies);
                self.depth.absorb(&replies);
                self.stencil.absorb(&replies);
                self.msaa.absorb(&replies);
                self.occlusion.absorb(&replies);
                self.occlusion_values.absorb(&replies);
                self.timestamp.absorb(&replies);
                self.clamp.absorb(&replies);
                self.first_instance.absorb(&replies);
                self.texture_sample.absorb(&replies);
                self.bc_sample.absorb(&replies);
                self.pass_span.absorb(&replies);
                None
            }
            Some(Err(error)) => Some(error),
            None => None,
        }
    }

    /// Whether the device this page opened has the browser's
    /// `indirect-first-instance`.
    ///
    /// [`clamp_supported`](Self::clamp_supported)'s shape and its reason: a fact
    /// the *device* reported, so a probe that could not run says why rather than
    /// being silently skipped.
    fn first_instance_supported(&mut self) -> bool {
        self.opened()
            .is_some_and(|caps| caps.features.contains(Features::INDIRECT_FIRST_INSTANCE))
    }

    /// Encode the first-instance setup frame: two colour targets, one pipeline,
    /// the args and index buffers, a pass into each target that clears and
    /// records one `draw_indexed_indirect`, the two copies into one buffer, and
    /// the request that reads both blocks back.
    ///
    /// **One frame, two passes, one reply** — [`request_clamp`](Self::request_clamp)'s
    /// shape, and the two draws are in passes of their own for its reason: what
    /// is being compared is where each draw landed, and one target could only
    /// hold whichever drew last.
    ///
    /// The two draws differ in the offset they read their arguments from and in
    /// nothing else, so what separates their pictures is the `firstInstance` in
    /// the structure at that offset. [`PROBE_FIRST_INSTANCE_ARGS_BYTES`] says
    /// which reading of the buffer each outcome is.
    ///
    /// The writes are recorded before the encoder so `queue.writeBuffer` is
    /// ordered on the queue ahead of the submit that reads the buffers.
    ///
    /// `false` on three counts, and the third is not a failure:
    ///
    /// * no device has opened — [`request_readback`](Self::request_readback)'s
    ///   ordering rule, since every command here is a device method;
    /// * the channel had no room, or another channel is installed;
    /// * **the device opened without [`Features::INDIRECT_FIRST_INSTANCE`]**,
    ///   which leaves the probe [`FIRST_INSTANCE_UNSUPPORTED`] and encodes
    ///   nothing. Core WebGPU accepts only a zero `firstInstance` in an indirect
    ///   draw, and a frame that quietly zeroed both structures instead would read
    ///   back two identical blocks and call that a pass.
    fn request_first_instance(&mut self) -> bool {
        if self.opened().is_none() {
            return false;
        }
        if !self.first_instance_supported() {
            self.first_instance = GatedReadbackState::Unsupported;
            return false;
        }
        let Some(channel) = self.channel() else {
            return false;
        };
        let encoded = channel
            .encode(|stream| {
                stream.create_image(
                    PROBE_FIRST_INSTANCE_ZERO_IMAGE,
                    &probe_first_instance_image_desc("crcbl-webgpu first-instance zero image"),
                );
                stream.create_image_view(
                    PROBE_FIRST_INSTANCE_ZERO_VIEW,
                    &PROBE_FIRST_INSTANCE_ZERO_VIEW_DESC,
                );
                stream.create_image(
                    PROBE_FIRST_INSTANCE_ONE_IMAGE,
                    &probe_first_instance_image_desc("crcbl-webgpu first-instance one image"),
                );
                stream.create_image_view(
                    PROBE_FIRST_INSTANCE_ONE_VIEW,
                    &PROBE_FIRST_INSTANCE_ONE_VIEW_DESC,
                );
                stream.create_buffer(
                    PROBE_FIRST_INSTANCE_BUFFER,
                    &probe_first_instance_buffer_desc(),
                );
                stream.create_buffer(
                    PROBE_FIRST_INSTANCE_ARGS_BUFFER,
                    &probe_first_instance_args_buffer_desc(),
                );
                stream.create_buffer(
                    PROBE_FIRST_INSTANCE_INDEX_BUFFER,
                    &probe_first_instance_index_buffer_desc(),
                );
                stream.create_shader_module(
                    PROBE_FIRST_INSTANCE_SHADER_MODULE,
                    &PROBE_FIRST_INSTANCE_SHADER_MODULE_DESC,
                );
                stream.create_pipeline_layout(
                    PROBE_FIRST_INSTANCE_PIPELINE_LAYOUT,
                    &PROBE_FIRST_INSTANCE_PIPELINE_LAYOUT_DESC,
                );
                stream.create_graphics_pipeline(
                    PROBE_FIRST_INSTANCE_PIPELINE,
                    &probe_first_instance_pipeline_desc(),
                );
                stream.write_buffer(
                    PROBE_FIRST_INSTANCE_ARGS_BUFFER,
                    0,
                    &PROBE_FIRST_INSTANCE_ARGS_BYTES,
                );
                stream.write_buffer(
                    PROBE_FIRST_INSTANCE_INDEX_BUFFER,
                    0,
                    &PROBE_FIRST_INSTANCE_INDEX_BYTES,
                );
                stream.create_command_encoder(&CommandEncoderDesc {
                    label: Some("crcbl-webgpu first-instance encoder"),
                    queue: PROBE_FIRST_INSTANCE_QUEUE,
                });
                let zero = [probe_first_instance_color_attachment(
                    PROBE_FIRST_INSTANCE_ZERO_VIEW,
                )];
                stream.begin_render_pass(&RenderPassDesc {
                    label: Some("crcbl-webgpu first-instance zero pass"),
                    color_attachments: &zero,
                    depth_stencil_attachment: None,
                    render_area: Rect2d::from_size(
                        PROBE_FIRST_INSTANCE_SIZE,
                        PROBE_FIRST_INSTANCE_SIZE,
                    ),
                    timestamp_writes: None,
                    statistics_writes: None,
                });
                stream.bind_graphics_pipeline(PROBE_FIRST_INSTANCE_PIPELINE);
                stream.bind_index_buffer(PROBE_FIRST_INSTANCE_INDEX_BUFFER, 0, IndexFormat::Uint16);
                stream.draw_indexed_indirect(
                    PROBE_FIRST_INSTANCE_ARGS_BUFFER,
                    PROBE_FIRST_INSTANCE_ZERO_OFFSET,
                    PROBE_FIRST_INSTANCE_DRAWS,
                    PROBE_INDIRECT_TIGHT_STRIDE,
                );
                stream.end_render_pass();
                let one = [probe_first_instance_color_attachment(
                    PROBE_FIRST_INSTANCE_ONE_VIEW,
                )];
                stream.begin_render_pass(&RenderPassDesc {
                    label: Some("crcbl-webgpu first-instance one pass"),
                    color_attachments: &one,
                    depth_stencil_attachment: None,
                    render_area: Rect2d::from_size(
                        PROBE_FIRST_INSTANCE_SIZE,
                        PROBE_FIRST_INSTANCE_SIZE,
                    ),
                    timestamp_writes: None,
                    statistics_writes: None,
                });
                stream.bind_graphics_pipeline(PROBE_FIRST_INSTANCE_PIPELINE);
                stream.bind_index_buffer(PROBE_FIRST_INSTANCE_INDEX_BUFFER, 0, IndexFormat::Uint16);
                stream.draw_indexed_indirect(
                    PROBE_FIRST_INSTANCE_ARGS_BUFFER,
                    PROBE_FIRST_INSTANCE_ONE_OFFSET,
                    PROBE_FIRST_INSTANCE_DRAWS,
                    PROBE_INDIRECT_TIGHT_STRIDE,
                );
                stream.end_render_pass();
                // The zero draw's block first, so the readback's two halves are
                // in the order the gate names them.
                stream.copy_image_to_buffer(&probe_first_instance_copy(
                    PROBE_FIRST_INSTANCE_ZERO_IMAGE,
                    0,
                ));
                stream.copy_image_to_buffer(&probe_first_instance_copy(
                    PROBE_FIRST_INSTANCE_ONE_IMAGE,
                    PROBE_FIRST_INSTANCE_BLOCK_BYTES,
                ));
                stream.finish(PROBE_FIRST_INSTANCE_COMMAND_BUFFER);
                stream.submit(&SubmitInfo::new(&[PROBE_FIRST_INSTANCE_COMMAND_BUFFER]));
                stream.request_readback(
                    PROBE_FIRST_INSTANCE_READBACK,
                    &ReadbackDesc {
                        label: Some("crcbl-webgpu first-instance readback"),
                        buffer: PROBE_FIRST_INSTANCE_BUFFER,
                        offset: 0,
                        size: probe_first_instance_buffer_desc().size,
                        after: None,
                    },
                )
            })
            .is_some();
        if encoded {
            self.first_instance = GatedReadbackState::Active(ReadbackState::Requested);
        }
        encoded
    }

    /// Encode one [`poll_readback`](crate::StreamWriter::poll_readback) for the
    /// first-instance readback and register its wait, unless it is already
    /// waiting, ready or unsupported — [`poll_clamp`](Self::poll_clamp)'s
    /// protocol on the first-instance handle.
    fn poll_first_instance(&mut self) -> bool {
        if !self.first_instance.can_poll() {
            return false;
        }
        let Some(channel) = self.channel() else {
            return false;
        };
        let Some(sequence) =
            channel.encode_awaited(|stream| stream.poll_readback(PROBE_FIRST_INSTANCE_READBACK))
        else {
            return false;
        };
        self.first_instance = GatedReadbackState::Active(ReadbackState::Waiting { sequence });
        true
    }

    /// Drain, absorb, and report where the first-instance readback has got to.
    fn first_instance_state(&mut self) -> u32 {
        if let Some(error) = self.drain() {
            self.first_instance = GatedReadbackState::Active(ReadbackState::Undecodable {
                reason: error.to_string(),
            });
            return FIRST_INSTANCE_UNDECODABLE;
        }
        match &self.first_instance {
            GatedReadbackState::Active(ReadbackState::Unasked) => FIRST_INSTANCE_UNASKED,
            GatedReadbackState::Active(ReadbackState::Requested) => FIRST_INSTANCE_REQUESTED,
            GatedReadbackState::Active(ReadbackState::Waiting { .. }) => FIRST_INSTANCE_WAITING,
            GatedReadbackState::Active(ReadbackState::Pending) => FIRST_INSTANCE_PENDING,
            GatedReadbackState::Active(ReadbackState::Ready { .. }) => FIRST_INSTANCE_READY,
            GatedReadbackState::Active(ReadbackState::Failed { .. }) => FIRST_INSTANCE_FAILED,
            GatedReadbackState::Active(ReadbackState::Undecodable { .. }) => {
                FIRST_INSTANCE_UNDECODABLE
            }
            GatedReadbackState::Unsupported => FIRST_INSTANCE_UNSUPPORTED,
        }
    }

    /// The bytes the first-instance readback came back with, or an empty slice
    /// if it has not.
    fn first_instance_bytes(&self) -> &[u8] {
        self.first_instance.bytes()
    }

    /// Encode the texture-sampling setup frame and register its readback.
    ///
    /// `false` on two counts, and neither of them is a feature:
    ///
    /// * no device has opened — [`request_readback`](Self::request_readback)'s
    ///   ordering rule, since every command here is a device method;
    /// * the channel had no room, or another channel is installed.
    ///
    /// **There is no third**, which is the difference between this probe and the
    /// two beside it. [`request_clamp`](Self::request_clamp) and
    /// [`request_first_instance`](Self::request_first_instance) each refuse on a
    /// device that withheld an optional feature; sampling a `rgba8unorm` texture
    /// is core WebGPU, so every device that opens at all can run this frame.
    fn request_texture_sample(&mut self) -> bool {
        if self.opened().is_none() {
            return false;
        }
        let Some(channel) = self.channel() else {
            return false;
        };
        let encoded = channel
            .encode(|stream| {
                stream.create_image(
                    PROBE_TEXTURE_SAMPLE_SOURCE_IMAGE,
                    &PROBE_TEXTURE_SAMPLE_SOURCE_IMAGE_DESC,
                );
                stream.create_image_view(
                    PROBE_TEXTURE_SAMPLE_SOURCE_VIEW,
                    &PROBE_TEXTURE_SAMPLE_SOURCE_VIEW_DESC,
                );
                stream.create_image(
                    PROBE_TEXTURE_SAMPLE_TARGET_IMAGE,
                    &PROBE_TEXTURE_SAMPLE_TARGET_IMAGE_DESC,
                );
                stream.create_image_view(
                    PROBE_TEXTURE_SAMPLE_TARGET_VIEW,
                    &PROBE_TEXTURE_SAMPLE_TARGET_VIEW_DESC,
                );
                stream.create_buffer(
                    PROBE_TEXTURE_SAMPLE_UPLOAD_BUFFER,
                    &probe_texture_sample_upload_buffer_desc(),
                );
                stream.create_buffer(
                    PROBE_TEXTURE_SAMPLE_BUFFER,
                    &probe_texture_sample_buffer_desc(),
                );
                stream.create_sampler(
                    PROBE_TEXTURE_SAMPLE_SAMPLER,
                    &PROBE_TEXTURE_SAMPLE_SAMPLER_DESC,
                );
                // The layout before the group that names it, and both before the
                // pipeline layout built from the layout.
                stream.create_bind_group_layout(
                    PROBE_TEXTURE_SAMPLE_BIND_GROUP_LAYOUT,
                    &PROBE_TEXTURE_SAMPLE_BIND_GROUP_LAYOUT_DESC,
                );
                stream.create_bind_group(
                    PROBE_TEXTURE_SAMPLE_BIND_GROUP,
                    &PROBE_TEXTURE_SAMPLE_BIND_GROUP_DESC,
                );
                stream.create_shader_module(
                    PROBE_TEXTURE_SAMPLE_SHADER_MODULE,
                    &PROBE_TEXTURE_SAMPLE_SHADER_MODULE_DESC,
                );
                stream.create_pipeline_layout(
                    PROBE_TEXTURE_SAMPLE_PIPELINE_LAYOUT,
                    &PROBE_TEXTURE_SAMPLE_PIPELINE_LAYOUT_DESC,
                );
                stream.create_graphics_pipeline(
                    PROBE_TEXTURE_SAMPLE_PIPELINE,
                    &probe_texture_sample_pipeline_desc(),
                );
                stream.write_buffer(
                    PROBE_TEXTURE_SAMPLE_UPLOAD_BUFFER,
                    0,
                    &PROBE_TEXTURE_SAMPLE_UPLOAD_BYTES,
                );
                stream.create_command_encoder(&CommandEncoderDesc {
                    label: Some("crcbl-webgpu texture-sample encoder"),
                    queue: PROBE_TEXTURE_SAMPLE_QUEUE,
                });
                // The four colours reach the source image here, before the pass
                // that samples it. WebGPU tracks the hazard itself, which is why
                // no barrier sits between the two.
                stream.copy_buffer_to_image(&probe_texture_sample_upload_copy());
                let target = [probe_texture_sample_color_attachment()];
                stream.begin_render_pass(&RenderPassDesc {
                    label: Some("crcbl-webgpu texture-sample pass"),
                    color_attachments: &target,
                    depth_stencil_attachment: None,
                    render_area: Rect2d::from_size(
                        PROBE_TEXTURE_SAMPLE_SIZE,
                        PROBE_TEXTURE_SAMPLE_SIZE,
                    ),
                    timestamp_writes: None,
                    statistics_writes: None,
                });
                stream.bind_graphics_pipeline(PROBE_TEXTURE_SAMPLE_PIPELINE);
                stream.bind_group(
                    0,
                    PROBE_TEXTURE_SAMPLE_BIND_GROUP,
                    &[],
                    PROBE_TEXTURE_SAMPLE_PIPELINE_LAYOUT,
                );
                stream.draw(0..PROBE_TEXTURE_SAMPLE_CORNERS, 0..1);
                stream.end_render_pass();
                stream.copy_image_to_buffer(&probe_texture_sample_readback_copy());
                stream.finish(PROBE_TEXTURE_SAMPLE_COMMAND_BUFFER);
                stream.submit(&SubmitInfo::new(&[PROBE_TEXTURE_SAMPLE_COMMAND_BUFFER]));
                stream.request_readback(
                    PROBE_TEXTURE_SAMPLE_READBACK,
                    &ReadbackDesc {
                        label: Some("crcbl-webgpu texture-sample readback"),
                        buffer: PROBE_TEXTURE_SAMPLE_BUFFER,
                        offset: 0,
                        size: probe_texture_sample_buffer_desc().size,
                        after: None,
                    },
                )
            })
            .is_some();
        if encoded {
            self.texture_sample = ReadbackState::Requested;
        }
        encoded
    }

    /// Encode one [`poll_readback`](crate::StreamWriter::poll_readback) for the
    /// texture-sampling readback and register its wait, unless it is already
    /// waiting or ready — [`poll_first_instance`](Self::poll_first_instance)'s
    /// protocol on the texture-sampling handle.
    fn poll_texture_sample(&mut self) -> bool {
        if !self.texture_sample.can_poll() {
            return false;
        }
        let Some(channel) = self.channel() else {
            return false;
        };
        let Some(sequence) =
            channel.encode_awaited(|stream| stream.poll_readback(PROBE_TEXTURE_SAMPLE_READBACK))
        else {
            return false;
        };
        self.texture_sample = ReadbackState::Waiting { sequence };
        true
    }

    /// Drain, absorb, and report where the texture-sampling readback has got to.
    fn texture_sample_state(&mut self) -> u32 {
        if let Some(error) = self.drain() {
            self.texture_sample = ReadbackState::Undecodable {
                reason: error.to_string(),
            };
            return TEXTURE_SAMPLE_UNDECODABLE;
        }
        match &self.texture_sample {
            ReadbackState::Unasked => TEXTURE_SAMPLE_UNASKED,
            ReadbackState::Requested => TEXTURE_SAMPLE_REQUESTED,
            ReadbackState::Waiting { .. } => TEXTURE_SAMPLE_WAITING,
            ReadbackState::Pending => TEXTURE_SAMPLE_PENDING,
            ReadbackState::Ready { .. } => TEXTURE_SAMPLE_READY,
            ReadbackState::Failed { .. } => TEXTURE_SAMPLE_FAILED,
            ReadbackState::Undecodable { .. } => TEXTURE_SAMPLE_UNDECODABLE,
        }
    }

    /// The bytes the texture-sampling readback came back with, or an empty slice
    /// if it has not.
    fn texture_sample_bytes(&self) -> &[u8] {
        self.texture_sample.bytes()
    }

    /// Whether the device this page opened has the browser's
    /// `texture-compression-bc`.
    ///
    /// [`first_instance_supported`](Self::first_instance_supported)'s shape and
    /// its reason: a fact the *device* reported, so a probe that could not run
    /// says why rather than being silently skipped.
    fn bc_sample_supported(&mut self) -> bool {
        self.opened()
            .is_some_and(|caps| caps.features.contains(Features::TEXTURE_COMPRESSION_BC))
    }

    /// Encode the BC setup frame: a `Bc1RgbaUnorm` source and group AJ's target,
    /// the upload buffer written with [`PROBE_BC_SAMPLE_UPLOAD_BYTES`] and
    /// copied into the source at [`PROBE_BC_SAMPLE_UPLOAD_ROW_TEXELS`], group
    /// AJ's sampler and shader, a bind group holding the compressed view and
    /// that sampler, a pass that draws a fullscreen quad sampling it, the copy
    /// out and the request.
    ///
    /// [`request_texture_sample`](Self::request_texture_sample)'s frame with the
    /// source's format changed, which is the whole of what this group varies.
    ///
    /// `false` on three counts, and the third is not a failure:
    ///
    /// * no device has opened — [`request_readback`](Self::request_readback)'s
    ///   ordering rule, since every command here is a device method;
    /// * the channel had no room, or another channel is installed;
    /// * **the device opened without [`Features::TEXTURE_COMPRESSION_BC`]**,
    ///   which leaves the probe [`BC_SAMPLE_UNSUPPORTED`] and encodes nothing.
    ///   WebGPU refuses a compressed texture on such a device, and the replayer
    ///   refuses it one step earlier still — `webgpuTextureFormatFor` in
    ///   `web/engine/gpu-replay.js` — so a frame encoded anyway would produce a
    ///   refusal per command and a readback of a buffer nothing wrote.
    fn request_bc_sample(&mut self) -> bool {
        if self.opened().is_none() {
            return false;
        }
        if !self.bc_sample_supported() {
            self.bc_sample = GatedReadbackState::Unsupported;
            return false;
        }
        let Some(channel) = self.channel() else {
            return false;
        };
        let encoded = channel
            .encode(|stream| {
                stream.create_image(
                    PROBE_BC_SAMPLE_SOURCE_IMAGE,
                    &PROBE_BC_SAMPLE_SOURCE_IMAGE_DESC,
                );
                stream.create_image_view(
                    PROBE_BC_SAMPLE_SOURCE_VIEW,
                    &PROBE_BC_SAMPLE_SOURCE_VIEW_DESC,
                );
                stream.create_image(
                    PROBE_BC_SAMPLE_TARGET_IMAGE,
                    &PROBE_BC_SAMPLE_TARGET_IMAGE_DESC,
                );
                stream.create_image_view(
                    PROBE_BC_SAMPLE_TARGET_VIEW,
                    &PROBE_BC_SAMPLE_TARGET_VIEW_DESC,
                );
                stream.create_buffer(
                    PROBE_BC_SAMPLE_UPLOAD_BUFFER,
                    &probe_bc_sample_upload_buffer_desc(),
                );
                stream.create_buffer(PROBE_BC_SAMPLE_BUFFER, &probe_bc_sample_buffer_desc());
                // Group AJ's sampler descriptor, on this probe's handle: nearest
                // on every filter, so each quadrant is one endpoint exactly.
                stream.create_sampler(PROBE_BC_SAMPLE_SAMPLER, &PROBE_TEXTURE_SAMPLE_SAMPLER_DESC);
                // The layout before the group that names it, and both before the
                // pipeline layout built from the layout.
                stream.create_bind_group_layout(
                    PROBE_BC_SAMPLE_BIND_GROUP_LAYOUT,
                    &PROBE_BC_SAMPLE_BIND_GROUP_LAYOUT_DESC,
                );
                stream.create_bind_group(
                    PROBE_BC_SAMPLE_BIND_GROUP,
                    &PROBE_BC_SAMPLE_BIND_GROUP_DESC,
                );
                stream.create_shader_module(
                    PROBE_BC_SAMPLE_SHADER_MODULE,
                    &PROBE_TEXTURE_SAMPLE_SHADER_MODULE_DESC,
                );
                stream.create_pipeline_layout(
                    PROBE_BC_SAMPLE_PIPELINE_LAYOUT,
                    &PROBE_BC_SAMPLE_PIPELINE_LAYOUT_DESC,
                );
                stream.create_graphics_pipeline(
                    PROBE_BC_SAMPLE_PIPELINE,
                    &probe_bc_sample_pipeline_desc(),
                );
                stream.write_buffer(
                    PROBE_BC_SAMPLE_UPLOAD_BUFFER,
                    0,
                    &PROBE_BC_SAMPLE_UPLOAD_BYTES,
                );
                stream.create_command_encoder(&CommandEncoderDesc {
                    label: Some("crcbl-webgpu bc-sample encoder"),
                    queue: PROBE_BC_SAMPLE_QUEUE,
                });
                // The blocks reach the compressed source here, before the pass
                // that samples it. WebGPU tracks the hazard itself, which is why
                // no barrier sits between the two.
                stream.copy_buffer_to_image(&probe_bc_sample_upload_copy());
                let target = [probe_sampled_quad_color_attachment(
                    PROBE_BC_SAMPLE_TARGET_VIEW,
                )];
                stream.begin_render_pass(&RenderPassDesc {
                    label: Some("crcbl-webgpu bc-sample pass"),
                    color_attachments: &target,
                    depth_stencil_attachment: None,
                    render_area: Rect2d::from_size(
                        PROBE_TEXTURE_SAMPLE_SIZE,
                        PROBE_TEXTURE_SAMPLE_SIZE,
                    ),
                    timestamp_writes: None,
                    statistics_writes: None,
                });
                stream.bind_graphics_pipeline(PROBE_BC_SAMPLE_PIPELINE);
                stream.bind_group(
                    0,
                    PROBE_BC_SAMPLE_BIND_GROUP,
                    &[],
                    PROBE_BC_SAMPLE_PIPELINE_LAYOUT,
                );
                stream.draw(0..PROBE_TEXTURE_SAMPLE_CORNERS, 0..1);
                stream.end_render_pass();
                stream.copy_image_to_buffer(&probe_sampled_quad_readback_copy(
                    PROBE_BC_SAMPLE_BUFFER,
                    PROBE_BC_SAMPLE_TARGET_IMAGE,
                ));
                stream.finish(PROBE_BC_SAMPLE_COMMAND_BUFFER);
                stream.submit(&SubmitInfo::new(&[PROBE_BC_SAMPLE_COMMAND_BUFFER]));
                stream.request_readback(
                    PROBE_BC_SAMPLE_READBACK,
                    &ReadbackDesc {
                        label: Some("crcbl-webgpu bc-sample readback"),
                        buffer: PROBE_BC_SAMPLE_BUFFER,
                        offset: 0,
                        size: probe_bc_sample_buffer_desc().size,
                        after: None,
                    },
                )
            })
            .is_some();
        if encoded {
            self.bc_sample = GatedReadbackState::Active(ReadbackState::Requested);
        }
        encoded
    }

    /// Encode one [`poll_readback`](crate::StreamWriter::poll_readback) for the
    /// BC readback and register its wait, unless it is already waiting or ready
    /// — [`poll_texture_sample`](Self::poll_texture_sample)'s protocol on the BC
    /// handle.
    fn poll_bc_sample(&mut self) -> bool {
        if !self.bc_sample.can_poll() {
            return false;
        }
        let Some(channel) = self.channel() else {
            return false;
        };
        let Some(sequence) =
            channel.encode_awaited(|stream| stream.poll_readback(PROBE_BC_SAMPLE_READBACK))
        else {
            return false;
        };
        self.bc_sample = GatedReadbackState::Active(ReadbackState::Waiting { sequence });
        true
    }

    /// Drain, absorb, and report where the BC readback has got to.
    fn bc_sample_state(&mut self) -> u32 {
        if let Some(error) = self.drain() {
            self.bc_sample = GatedReadbackState::Active(ReadbackState::Undecodable {
                reason: error.to_string(),
            });
            return BC_SAMPLE_UNDECODABLE;
        }
        match &self.bc_sample {
            GatedReadbackState::Active(ReadbackState::Unasked) => BC_SAMPLE_UNASKED,
            GatedReadbackState::Active(ReadbackState::Requested) => BC_SAMPLE_REQUESTED,
            GatedReadbackState::Active(ReadbackState::Waiting { .. }) => BC_SAMPLE_WAITING,
            GatedReadbackState::Active(ReadbackState::Pending) => BC_SAMPLE_PENDING,
            GatedReadbackState::Active(ReadbackState::Ready { .. }) => BC_SAMPLE_READY,
            GatedReadbackState::Active(ReadbackState::Failed { .. }) => BC_SAMPLE_FAILED,
            GatedReadbackState::Active(ReadbackState::Undecodable { .. }) => BC_SAMPLE_UNDECODABLE,
            GatedReadbackState::Unsupported => BC_SAMPLE_UNSUPPORTED,
        }
    }

    /// The bytes the BC readback came back with, or an empty slice if it has
    /// not.
    fn bc_sample_bytes(&self) -> &[u8] {
        self.bc_sample.bytes()
    }

    /// Walk a real [`WebGpuDevice`]'s whole
    /// [`supports`](crcbl_hal::Device::supports) matrix and hold every answer
    /// against [`DIVERGENCES`](crcbl_hal::DIVERGENCES), in every direction
    /// [`parity_verdict`] distinguishes.
    ///
    /// **`the_parity_report_matches_the_reviewed_divergence_list` in
    /// `crates/crcbl/tests/hal_seam_e2e.rs`, in a browser.** The rule is
    /// [`parity_verdict`]'s and so is that test's: a
    /// [`Support::No`](crcbl_hal::Support::No) needs a row on every device, a
    /// [`Support::Yes`](crcbl_hal::Support::Yes) for a listed pair means the row
    /// is stale, and a
    /// [`Support::NotOnThisDevice`](crcbl_hal::Support::NotOnThisDevice) is
    /// excused only when the device really did withhold the gate.
    ///
    /// # Why this exists at all
    ///
    /// Every `supports` answer this backend gives is a declaration nothing holds
    /// it to. The native seam suite is a native binary and this backend runs in a
    /// browser; the browser gate's other groups drive
    /// [`StreamWriter`](crate::StreamWriter) and the
    /// replayer and never construct a [`Device`]. This is what
    /// constructs one and reads its whole matrix.
    ///
    /// # The device is real; its channel is not, and does not need to be
    ///
    /// [`supports`](crcbl_hal::Device::supports) reads
    /// [`DeviceCaps::features`](crcbl_hal::DeviceCaps) and encodes nothing, so
    /// the device is built around [`opened`](Self::opened) — **the caps the
    /// browser reported for the device this page actually opened** — over a
    /// [`SharedChannel::new`] that is never installed and never written to. That
    /// is what makes this report safe to run at any point in the page's order: it
    /// puts no command on the stream, registers no wait and drains nothing, so it
    /// can neither be stranded by work queued ahead of it nor strand anything
    /// behind it. Taking the page's own channel would need a [`SharedChannel`]
    /// built from the probe's [`Rc`], which exists only on `wasm32` — a one-sided
    /// `cfg` for a channel no call here would touch.
    ///
    /// # What this device can and cannot settle
    ///
    /// [`probe_device_desc`] asks for **one optional feature**, so the
    /// capabilities whose answers come from
    /// [`Support::granted`](crcbl_hal::Support::granted) are
    /// [`UnprovableHere`](ParityVerdict::UnprovableHere) on this page — with the
    /// one exception of `TimestampQuery` on a browser that has
    /// `timestamp-query`, which this device does ask for. Everywhere else the
    /// device withheld the gate, and a run that cannot answer is not a pass.
    /// [`held`](ParityReport::held) is the count that *was* settled, beside
    /// [`checked`](ParityReport::checked), so a report cannot look complete by
    /// being empty. Every other capability — every `Support::No` and every
    /// `Support::Yes` — is held here exactly as the native suite holds it.
    fn run_parity(&mut self) -> u32 {
        let Some(caps) = self.opened() else {
            self.parity = ParityReport::new();
            self.parity.state = PARITY_NO_DEVICE;
            return PARITY_NO_DEVICE;
        };
        // No surface reaches this device: the parity run asks capabilities and
        // configures no swapchain, so a canvas query has nothing to answer.
        let surfaces = Arc::new(SurfaceTable::new(Err(
            "the parity device presents to no surface".to_string(),
        )));
        let device = WebGpuDevice::new(SharedChannel::new(), caps, HandlePool::new(), surfaces);
        // Read off the device rather than written here: a report that named the
        // backend itself would go on agreeing with the list after the device
        // started answering as something else.
        let backend = device.backend();
        let features = device.caps().features;

        let mut report = String::new();
        let mut failures = String::new();
        let mut checked: u32 = 0;
        let mut held: u32 = 0;
        for capability in Capability::ALL {
            let declared = device.supports(*capability);
            let verdict = parity_verdict(*capability, backend, declared, features);
            let why = declared.reason().unwrap_or("no reason given");
            checked = checked.saturating_add(1);
            if !report.is_empty() {
                report.push(' ');
            }
            report.push_str(capability.name());
            match verdict {
                // The stale direction, and the one `parity_verdict` cannot answer
                // on its own: it reports that the backend performs the capability,
                // and whether that contradicts a row is this report's question.
                ParityVerdict::Supported => {
                    held = held.saturating_add(1);
                    match divergence(*capability, backend) {
                        Some(entry) => {
                            report.push_str("=yes:STALE-ROW");
                            let _ = writeln!(
                                failures,
                                "{capability}: DIVERGENCES says {backend} lacks it — {} — and this \
                                 device has it. Delete the entry.",
                                entry.why
                            );
                        }
                        None => report.push_str("=yes"),
                    }
                }
                ParityVerdict::Reviewed(_) => {
                    held = held.saturating_add(1);
                    report.push_str("=no:reviewed");
                }
                // Not a failure and not a pass: this device withheld the gate, so
                // the run learnt nothing about the backend. Counted out of `held`
                // rather than folded into the greens.
                ParityVerdict::UnprovableHere(_) => report.push_str("=unprovable-here"),
                ParityVerdict::Unreviewed => {
                    held = held.saturating_add(1);
                    report.push_str("=no:UNREVIEWED");
                    let _ = writeln!(
                        failures,
                        "{capability}: {backend} refuses it ({why}) and no DIVERGENCES entry says \
                         why. Add one with the reason, or fix the backend.",
                    );
                }
                ParityVerdict::FalseDeviceGate => {
                    held = held.saturating_add(1);
                    report.push_str("=no:FALSE-DEVICE-GATE");
                    let _ = writeln!(
                        failures,
                        "{capability}: {backend} blamed this device ({why}), but the device \
                         withheld nothing — the capability's gate is {:?} and this device reports \
                         {:?}. Declare Support::No with a reason and add a DIVERGENCES row, or fix \
                         the backend.",
                        capability.gating_feature(),
                        features
                    );
                }
            }
        }

        let state = if failures.is_empty() {
            PARITY_MATCHED
        } else {
            PARITY_MISMATCHED
        };
        self.parity = ParityReport {
            state,
            checked,
            held,
            report,
            failures,
        };
        state
    }
}

/// The JS→wasm ABI. See the [module docs](self) for the whole contract.
///
/// `#[unsafe(no_mangle)]` only on `wasm32`. None of these is `unsafe`: none
/// dereferences a pointer the caller supplied.
pub mod shim {
    use super::PROBE;

    pub use super::adapter::shim::*;
    pub use super::clamp::shim::*;
    pub use super::copy_chain::shim::*;
    pub use super::depth::shim::*;
    pub use super::device::shim::*;
    pub use super::dispatch::shim::*;
    pub use super::dispatch_indirect::shim::*;
    pub use super::draw::shim::*;
    pub use super::fill::shim::*;
    pub use super::indirect_draw::shim::*;
    pub use super::msaa::shim::*;
    pub use super::occlusion::shim::*;
    pub use super::pass_span::shim::*;
    pub use super::pipelines::shim::*;
    pub use super::present::shim::*;
    pub use super::readback::shim::*;
    pub use super::reconfigure::shim::*;
    pub use super::resources::shim::*;
    pub use super::stencil::shim::*;
    pub use super::surface_caps::shim::*;
    pub use super::timestamp::shim::*;

    /// Whether the device this page opened has the browser's
    /// `indirect-first-instance`.
    ///
    /// **Read before `__crcbl_web_gpu_probe_first_instance`, and the reason the
    /// first-instance probe has a flag of its own**: it is what says whether a
    /// [`super::FIRST_INSTANCE_UNSUPPORTED`] is a device that withheld the
    /// feature or a request that never happened. `0` before a device opens.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_first_instance_supported() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => u32::from(probe.first_instance_supported()),
            Err(_) => 0,
        })
    }

    /// Encode the first-instance setup frame — the two targets, the one
    /// pipeline, the args and index buffers, a pass into each target that draws
    /// the same quad off an argument structure of its own, the two copies, the
    /// submit and the readback request.
    ///
    /// `1` when the frame is on the stream, `0` if no device has opened, the
    /// device opened without `indirect-first-instance`, the probe is re-entered,
    /// or another channel is installed.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_first_instance() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => u32::from(probe.request_first_instance()),
            Err(_) => 0,
        })
    }

    /// Poll the first-instance readback once. `1` when a poll is on the stream,
    /// `0` when there is nothing to poll for.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_first_instance_poll() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => u32::from(probe.poll_first_instance()),
            Err(_) => 0,
        })
    }

    /// Drain, and answer one of the `FIRST_INSTANCE_*` codes.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_first_instance_state() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => probe.first_instance_state(),
            Err(_) => super::FIRST_INSTANCE_UNASKED,
        })
    }

    /// Where the reason belonging to the last
    /// [`__crcbl_web_gpu_probe_first_instance_state`] starts — the browser's
    /// words under [`FIRST_INSTANCE_FAILED`](super::FIRST_INSTANCE_FAILED), the
    /// decode error under
    /// [`FIRST_INSTANCE_UNDECODABLE`](super::FIRST_INSTANCE_UNDECODABLE), and
    /// empty otherwise. Allocates nothing.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_first_instance_reason_ptr() -> *const u8 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => probe.first_instance.reason().as_ptr(),
            Err(_) => core::ptr::null(),
        })
    }

    /// How long that reason is, in UTF-8 bytes. Allocates nothing.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_first_instance_reason_len() -> u32 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => u32::try_from(probe.first_instance.reason().len()).unwrap_or(u32::MAX),
            Err(_) => 0,
        })
    }

    /// Where the two targets' texels start, once
    /// [`__crcbl_web_gpu_probe_first_instance_state`] answers
    /// [`super::FIRST_INSTANCE_READY`] — the zero draw's block first. Null while
    /// it has not; the pointer is stable until the next drain.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_first_instance_bytes_ptr() -> *const u8 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => probe.first_instance_bytes().as_ptr(),
            Err(_) => core::ptr::null(),
        })
    }

    /// How many bytes [`__crcbl_web_gpu_probe_first_instance_bytes_ptr`] points
    /// at — the first-instance readback's length, or `0` if it has not answered.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_first_instance_bytes_len() -> u32 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => u32::try_from(probe.first_instance_bytes().len()).unwrap_or(u32::MAX),
            Err(_) => 0,
        })
    }

    /// Encode the texture-sampling setup frame — a two-by-two source image
    /// uploaded with four different texels, a nearest sampler, a bind group
    /// holding the source's view and that sampler, one pipeline, a pass that
    /// draws a fullscreen quad sampling the source, the copy and the readback
    /// request.
    ///
    /// `1` when the frame is on the stream, `0` if no device has opened, the
    /// probe is re-entered, or another channel is installed.
    ///
    /// **No `_supported` flag beside it**, unlike the depth-clamp and
    /// first-instance probes: sampling is core WebGPU, so there is nothing a
    /// device can withhold and no absent branch for this export to explain.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_texture_sample() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => u32::from(probe.request_texture_sample()),
            Err(_) => 0,
        })
    }

    /// Poll the texture-sampling readback once. `1` when a poll is on the
    /// stream, `0` when there is nothing to poll for.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_texture_sample_poll() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => u32::from(probe.poll_texture_sample()),
            Err(_) => 0,
        })
    }

    /// Drain, and answer one of the `TEXTURE_SAMPLE_*` codes.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_texture_sample_state() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => probe.texture_sample_state(),
            Err(_) => super::TEXTURE_SAMPLE_UNASKED,
        })
    }

    /// Where the reason belonging to the last
    /// [`__crcbl_web_gpu_probe_texture_sample_state`] starts — the browser's
    /// words under [`TEXTURE_SAMPLE_FAILED`](super::TEXTURE_SAMPLE_FAILED), the
    /// decode error under
    /// [`TEXTURE_SAMPLE_UNDECODABLE`](super::TEXTURE_SAMPLE_UNDECODABLE), and
    /// empty otherwise. Allocates nothing.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_texture_sample_reason_ptr() -> *const u8 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => probe.texture_sample.reason().as_ptr(),
            Err(_) => core::ptr::null(),
        })
    }

    /// How long that reason is, in UTF-8 bytes. Allocates nothing.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_texture_sample_reason_len() -> u32 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => u32::try_from(probe.texture_sample.reason().len()).unwrap_or(u32::MAX),
            Err(_) => 0,
        })
    }

    /// Where the sampled target's texels start, once
    /// [`__crcbl_web_gpu_probe_texture_sample_state`] answers
    /// [`super::TEXTURE_SAMPLE_READY`]. Null while it has not; the pointer is
    /// stable until the next drain.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_texture_sample_bytes_ptr() -> *const u8 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => probe.texture_sample_bytes().as_ptr(),
            Err(_) => core::ptr::null(),
        })
    }

    /// How many bytes [`__crcbl_web_gpu_probe_texture_sample_bytes_ptr`] points
    /// at — the texture-sampling readback's length, or `0` if it has not
    /// answered.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_texture_sample_bytes_len() -> u32 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => u32::try_from(probe.texture_sample_bytes().len()).unwrap_or(u32::MAX),
            Err(_) => 0,
        })
    }

    /// Whether the device this page opened has the browser's
    /// `texture-compression-bc`.
    ///
    /// `1` when it does. Read this to tell a device that withheld the feature
    /// from a request that never happened. `0` before a device opens.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_bc_sample_supported() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => u32::from(probe.bc_sample_supported()),
            Err(_) => 0,
        })
    }

    /// Encode the BC setup frame — a `Bc1RgbaUnorm` source uploaded with four
    /// single-endpoint blocks, group AJ's nearest sampler and shader, a bind
    /// group holding the compressed view and that sampler, one pipeline, a pass
    /// that draws a fullscreen quad sampling the source, the copy and the
    /// readback request.
    ///
    /// `1` when the frame is on the stream, `0` if no device has opened, the
    /// device opened without `texture-compression-bc`, the probe is re-entered,
    /// or another channel is installed.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_bc_sample() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => u32::from(probe.request_bc_sample()),
            Err(_) => 0,
        })
    }

    /// Poll the BC readback once. `1` when a poll is on the stream, `0` when
    /// there is nothing to poll for.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_bc_sample_poll() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => u32::from(probe.poll_bc_sample()),
            Err(_) => 0,
        })
    }

    /// Drain, and answer one of the `BC_SAMPLE_*` codes.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_bc_sample_state() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => probe.bc_sample_state(),
            Err(_) => super::BC_SAMPLE_UNASKED,
        })
    }

    /// Where the reason belonging to the last
    /// [`__crcbl_web_gpu_probe_bc_sample_state`] starts — the browser's words
    /// under [`BC_SAMPLE_FAILED`](super::BC_SAMPLE_FAILED), the decode error
    /// under [`BC_SAMPLE_UNDECODABLE`](super::BC_SAMPLE_UNDECODABLE), and empty
    /// otherwise. Allocates nothing.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_bc_sample_reason_ptr() -> *const u8 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => probe.bc_sample.reason().as_ptr(),
            Err(_) => core::ptr::null(),
        })
    }

    /// How long that reason is, in UTF-8 bytes. Allocates nothing.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_bc_sample_reason_len() -> u32 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => u32::try_from(probe.bc_sample.reason().len()).unwrap_or(u32::MAX),
            Err(_) => 0,
        })
    }

    /// Where the decoded target's texels start, once
    /// [`__crcbl_web_gpu_probe_bc_sample_state`] answers
    /// [`super::BC_SAMPLE_READY`]. Null while it has not; the pointer is stable
    /// until the next drain.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_bc_sample_bytes_ptr() -> *const u8 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => probe.bc_sample_bytes().as_ptr(),
            Err(_) => core::ptr::null(),
        })
    }

    /// How many bytes [`__crcbl_web_gpu_probe_bc_sample_bytes_ptr`] points at —
    /// the BC readback's length, or `0` if it has not answered.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_bc_sample_bytes_len() -> u32 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => u32::try_from(probe.bc_sample_bytes().len()).unwrap_or(u32::MAX),
            Err(_) => 0,
        })
    }

    /// Run the parity report against the device the browser opened, and answer
    /// one of the `PARITY_*` codes.
    ///
    /// **THE ONE EXPORT HERE THAT ASKS THE BROWSER NOTHING.** Every other probe
    /// puts a command on the stream and waits; this one builds a
    /// [`WebGpuDevice`](crate::hal::WebGpuDevice) around the caps that already
    /// came back, walks its whole
    /// [`supports`](crcbl_hal::Device::supports) matrix and compares it with
    /// [`DIVERGENCES`](crcbl_hal::DIVERGENCES) — so it is one call with no `poll`
    /// and no `state` beside it, the way `__crcbl_web_gpu_probe_surface` is one
    /// call for its own reason. It
    /// neither drains nor encodes, so calling it disturbs no probe in flight.
    ///
    /// [`super::PARITY_NO_DEVICE`] when nothing has opened yet, which is ordering
    /// rather than failure — wait for [`__crcbl_web_gpu_probe_device_state`] to
    /// answer [`super::DEVICE_OPENED`]. **Allocates**, so any view onto wasm
    /// memory is built after it rather than before.
    ///
    /// Calling it twice reports twice: the report is rebuilt from the device's
    /// current caps each time and replaces the last one.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_parity() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => probe.run_parity(),
            Err(_) => super::PARITY_UNASKED,
        })
    }

    /// How many capabilities the last [`__crcbl_web_gpu_probe_parity`] walked —
    /// [`Capability::ALL`](crcbl_hal::Capability::ALL)'s length once it has run,
    /// and `0` when it has not.
    ///
    /// **The vacuity guard, and the reason it is exported at all**: a report that
    /// walked nothing agrees with every list there is, so the gate asserts this
    /// against the matrix it received rather than trusting a green verdict.
    /// Allocates nothing.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_parity_checked() -> u32 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => probe.parity.checked,
            Err(_) => 0,
        })
    }

    /// How many of those were **settled** rather than left unprovable by a
    /// device that withheld the capability's gating feature. Allocates nothing.
    ///
    /// Lower than [`__crcbl_web_gpu_probe_parity_checked`] here and equal to it
    /// in the native suite, because the device this probe opens asks for nothing
    /// optional — the [module docs](super#the-device-this-asks-for-and-why-it-asks-for-so-little)
    /// say why it asks for so little.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_parity_held() -> u32 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => probe.parity.held,
            Err(_) => 0,
        })
    }

    /// Where the matrix belonging to the last [`__crcbl_web_gpu_probe_parity`]
    /// starts — one `Capability=verdict` token per capability, space separated.
    /// Allocates nothing.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_parity_report_ptr() -> *const u8 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => probe.parity.report.as_ptr(),
            Err(_) => core::ptr::null(),
        })
    }

    /// How long that matrix is, in UTF-8 bytes. Allocates nothing.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_parity_report_len() -> u32 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => u32::try_from(probe.parity.report.len()).unwrap_or(u32::MAX),
            Err(_) => 0,
        })
    }

    /// Where the disagreements start — one per line, empty when the last
    /// [`__crcbl_web_gpu_probe_parity`] answered
    /// [`super::PARITY_MATCHED`]. Allocates nothing.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_parity_failures_ptr() -> *const u8 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => probe.parity.failures.as_ptr(),
            Err(_) => core::ptr::null(),
        })
    }

    /// How long that text is, in UTF-8 bytes. Allocates nothing.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_parity_failures_len() -> u32 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => u32::try_from(probe.parity.failures.len()).unwrap_or(u32::MAX),
            Err(_) => 0,
        })
    }
}

#[cfg(test)]
mod tests;
