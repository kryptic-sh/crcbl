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
//! | [`__crcbl_web_gpu_probe_stencil`](shim::__crcbl_web_gpu_probe_stencil) | `() -> i32` | Encode one frame — an `Rgba8Unorm` target and a [`Format::D24UnormS8Uint`] one, a pipeline comparing the stencil plane [`CompareOp::Equal`] against whatever the pass last set, a pass that clears the plane to [`PROBE_STENCIL_CLEARED`] and draws twice with `set_stencil_reference` before each, the copy, and a `request_readback` against [`PROBE_STENCIL_READBACK`]. `1`, or `0` if no device has opened, the probe is re-entered, or another channel is installed. |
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
    BindGroupLayoutHandle, BindingFlags, BindingKind, BindingResource, BufferCopy, BufferDesc,
    BufferHandle, BufferImageCopy, BufferUsage, Capability, ClearValue, ColorAttachment,
    ColorTargetState, ColorWrites, CommandBufferHandle, CommandEncoderDesc, CompareOp,
    ComputePassDesc, ComputePipelineDesc, ComputePipelineHandle, CullMode, DepthBias,
    DepthStencilAttachment, DepthStencilState, Device, Extent3d, Features, FilterMode, Format,
    FrontFace, GraphicsPipelineDesc, GraphicsPipelineHandle, ImageAspect, ImageDesc, ImageHandle,
    ImageSubresourceLayers, ImageSubresourceRange, ImageType, ImageUsage, ImageViewDesc,
    ImageViewHandle, ImageViewType, IndexFormat, LoadOp, MemoryLocation, MultisampleState,
    Offset3d, ParityVerdict, PassTimestampWrites, PipelineLayoutDesc, PipelineLayoutHandle,
    PolygonMode, PrimitiveState, PrimitiveTopology, QueryKind, QuerySetDesc, QuerySetHandle,
    QueueHandle, ReadbackDesc, ReadbackHandle, Rect2d, RenderPassDesc, SampleType,
    SamplerAddressMode, SamplerDesc, SamplerHandle, ShaderEntry, ShaderModuleDesc,
    ShaderModuleHandle, ShaderStages, StoreOp, SubmitInfo, divergence, parity_verdict,
};

use crate::device::DeviceProbe;
use crate::hal::instance::SurfaceTable;
use crate::hal::{HandlePool, SharedChannel, WebGpuDevice};
use crate::instance::{AdapterProbe, SurfaceCapsProbe};
use crate::reply::Reply;
use crate::web::{StreamChannel, install};

mod adapter;
mod copy_chain;
mod device;
mod dispatch;
mod dispatch_indirect;
mod draw;
mod fill;
mod indirect_draw;
mod limits;
mod pipelines;
mod present;
mod readback;
mod reconfigure;
mod resources;
mod surface_caps;

pub use adapter::*;
pub use copy_chain::*;
pub use device::*;
pub use dispatch::*;
pub use dispatch_indirect::*;
pub use draw::*;
pub use fill::*;
pub use indirect_draw::*;
pub use pipelines::*;
pub use present::*;
pub use readback::*;
pub use reconfigure::*;
pub use resources::*;
pub use surface_caps::*;

/// Nothing has been asked, or there is no channel to ask through.
pub const DEPTH_UNASKED: u32 = 0;
/// The setup frame — a [`Format::D32Float`] image and a view of it, the host
/// buffer, an encoder, a render pass whose only attachment is that view cleared
/// to [`PROBE_DEPTH_CLEAR`] and stored, an image→buffer copy of the **depth
/// plane**, the submit and the request — is on the stream, and no poll has been
/// issued.
pub const DEPTH_REQUESTED: u32 = 1;
/// A [`poll_readback`](crate::StreamWriter::poll_readback) is out and its reply
/// has not arrived.
pub const DEPTH_WAITING: u32 = 2;
/// The last poll was answered [`Pending`](crcbl_hal::ReadbackState::Pending):
/// the map has not resolved yet, so the next frame polls again.
pub const DEPTH_PENDING: u32 = 3;
/// The bytes are in. [`shim::__crcbl_web_gpu_probe_depth_bytes_ptr`] and
/// [`shim::__crcbl_web_gpu_probe_depth_bytes_len`] carry them — 64×64
/// `depth32float` texels, every one [`PROBE_DEPTH_CLEAR`] if the browser copied
/// a depth plane out to a buffer at all.
pub const DEPTH_READY: u32 = 4;
/// The committed reply buffer would not decode, or answered a command nobody
/// asked; the reason is the [`DecodeError`](crate::DecodeError).
/// [`DRAW_UNDECODABLE`]'s twin.
pub const DEPTH_UNDECODABLE: u32 = 5;
/// The browser refused the depth readback and said why: a
/// [`Reply::ReadbackFailed`] named this probe's poll. The reason is the
/// browser's own words, carried by
/// [`shim::__crcbl_web_gpu_probe_depth_reason_ptr`] and
/// [`shim::__crcbl_web_gpu_probe_depth_reason_len`].
///
/// **A settled code, not a step.** A readback is answered exactly once, so
/// nothing further is coming and the probe stops here instead of polling on
/// to the gate's deadline — which is what used to turn a named refusal into
/// a timeout.
pub const DEPTH_FAILED: u32 = 6;

/// Nothing has been asked, or there is no channel to ask through.
pub const STENCIL_UNASKED: u32 = 0;
/// The setup frame — a colour target and a [`Format::D24UnormS8Uint`]
/// depth-stencil target, a pipeline that compares the stencil plane
/// [`CompareOp::Equal`] against whatever the pass last set, a pass that clears
/// the plane to [`PROBE_STENCIL_CLEARED`] and draws twice with a
/// `set_stencil_reference` before each, the copy, the submit and the request —
/// is on the stream, and no poll has been issued.
pub const STENCIL_REQUESTED: u32 = 1;
/// A [`poll_readback`](crate::StreamWriter::poll_readback) is out and its reply
/// has not arrived.
pub const STENCIL_WAITING: u32 = 2;
/// The last poll was answered [`Pending`](crcbl_hal::ReadbackState::Pending):
/// the map has not resolved yet, so the next frame polls again.
pub const STENCIL_PENDING: u32 = 3;
/// The bytes are in. [`shim::__crcbl_web_gpu_probe_stencil_bytes_ptr`] and
/// [`shim::__crcbl_web_gpu_probe_stencil_bytes_len`] carry them — 64×64
/// `Rgba8Unorm` texels, every one [`PROBE_STENCIL_FIRST_BYTES`] if both
/// references reached the browser and were applied.
pub const STENCIL_READY: u32 = 4;
/// The committed reply buffer would not decode, or answered a command nobody
/// asked; the reason is the [`DecodeError`](crate::DecodeError).
/// [`DRAW_UNDECODABLE`]'s twin.
pub const STENCIL_UNDECODABLE: u32 = 5;
/// The browser refused the stencil readback and said why: a
/// [`Reply::ReadbackFailed`] named this probe's poll. The reason is the
/// browser's own words, carried by
/// [`shim::__crcbl_web_gpu_probe_stencil_reason_ptr`] and
/// [`shim::__crcbl_web_gpu_probe_stencil_reason_len`].
///
/// **A settled code, not a step.** A readback is answered exactly once, so
/// nothing further is coming and the probe stops here instead of polling on
/// to the gate's deadline — which is what used to turn a named refusal into
/// a timeout.
pub const STENCIL_FAILED: u32 = 6;

/// Nothing has been asked, or there is no channel to ask through.
pub const MSAA_UNASKED: u32 = 0;
/// The setup frame — a [`PROBE_MSAA_SAMPLES`]-sample colour target and a
/// single-sampled one, the prime that fills the second with
/// [`PROBE_MSAA_POISON_BYTES`], a pass whose only content is a clear of the
/// multisampled target and which names the single-sampled view in
/// [`ColorAttachment::resolve`], the copy, the submit and the request — is on the
/// stream, and no poll has been issued.
pub const MSAA_REQUESTED: u32 = 1;
/// A [`poll_readback`](crate::StreamWriter::poll_readback) is out and its reply
/// has not arrived.
pub const MSAA_WAITING: u32 = 2;
/// The last poll was answered [`Pending`](crcbl_hal::ReadbackState::Pending):
/// the map has not resolved yet, so the next frame polls again.
pub const MSAA_PENDING: u32 = 3;
/// The bytes are in. [`shim::__crcbl_web_gpu_probe_msaa_bytes_ptr`] and
/// [`shim::__crcbl_web_gpu_probe_msaa_bytes_len`] carry them — the resolve
/// target's `Rgba8Unorm` texels, every one [`PROBE_MSAA_CLEAR_BYTES`] if the
/// multisampled clear was resolved into it.
pub const MSAA_READY: u32 = 4;
/// The committed reply buffer would not decode, or answered a command nobody
/// asked; the reason is the [`DecodeError`](crate::DecodeError).
/// [`DRAW_UNDECODABLE`]'s twin.
pub const MSAA_UNDECODABLE: u32 = 5;
/// The **device** reported a
/// [`max_sample_count`](crcbl_hal::Limits::max_sample_count) below
/// [`PROBE_MSAA_SAMPLES`], so nothing was encoded: there is no multisampled
/// colour target for a resolve to resolve from, and a frame that made a
/// single-sampled one instead would pass while proving nothing.
/// [`shim::__crcbl_web_gpu_probe_msaa_samples`] is what the device reported.
///
/// The one code here with no [`STENCIL_UNASKED`] counterpart, because it is the
/// one probe whose fixture the device can refuse to supply.
pub const MSAA_UNSUPPORTED: u32 = 6;
/// The browser refused the MSAA readback and said why: a
/// [`Reply::ReadbackFailed`] named this probe's poll. The reason is the
/// browser's own words, carried by
/// [`shim::__crcbl_web_gpu_probe_msaa_reason_ptr`] and
/// [`shim::__crcbl_web_gpu_probe_msaa_reason_len`].
///
/// **A settled code, not a step.** A readback is answered exactly once, so
/// nothing further is coming and the probe stops here instead of polling on
/// to the gate's deadline — which is what used to turn a named refusal into
/// a timeout.
pub const MSAA_FAILED: u32 = 7;

/// Nothing has been asked, or there is no channel to ask through.
pub const OCCLUSION_UNASKED: u32 = 0;
/// The setup frame — a [`PROBE_OCCLUSION_QUERIES`]-query occlusion set, the
/// resolve destination filled with [`PROBE_OCCLUSION_SENTINEL`], the readback
/// buffer, an encoder that resets the whole range and resolves it over the
/// sentinel, the copy, the submit, the request, and the
/// [`query_results`](crate::StreamWriter::query_results) ask that reads the same
/// queries the other way — is on the stream, and no poll has been issued.
pub const OCCLUSION_REQUESTED: u32 = 1;
/// A [`poll_readback`](crate::StreamWriter::poll_readback) is out and its reply
/// has not arrived.
pub const OCCLUSION_WAITING: u32 = 2;
/// The last poll was answered [`Pending`](crcbl_hal::ReadbackState::Pending):
/// the map has not resolved yet, so the next frame polls again.
pub const OCCLUSION_PENDING: u32 = 3;
/// The bytes are in. [`shim::__crcbl_web_gpu_probe_occlusion_bytes_ptr`] and
/// [`shim::__crcbl_web_gpu_probe_occlusion_bytes_len`] carry them — one
/// little-endian `u64` per query, and every byte zero if the resolve reached the
/// destination and the set holds the unwritten queries it was created with.
pub const OCCLUSION_READY: u32 = 4;
/// The committed reply buffer would not decode, or answered a command nobody
/// asked; the reason is the [`DecodeError`](crate::DecodeError).
/// [`DRAW_UNDECODABLE`]'s twin.
pub const OCCLUSION_UNDECODABLE: u32 = 5;
/// The browser refused the occlusion readback and said why: a
/// [`Reply::ReadbackFailed`] named this probe's poll. The reason is the
/// browser's own words, carried by
/// [`shim::__crcbl_web_gpu_probe_occlusion_reason_ptr`] and
/// [`shim::__crcbl_web_gpu_probe_occlusion_reason_len`].
///
/// **A settled code, not a step.** A readback is answered exactly once, so
/// nothing further is coming and the probe stops here instead of polling on
/// to the gate's deadline — which is what used to turn a named refusal into
/// a timeout.
pub const OCCLUSION_FAILED: u32 = 6;

/// Nothing has asked for the values, or there is no channel to ask through.
pub const OCCLUSION_VALUES_UNASKED: u32 = 0;
/// The [`query_results`](crate::StreamWriter::query_results) ask is on the
/// stream and its [`Reply::QueryResults`] has not arrived.
///
/// **No poll, unlike every readback here.** The replayer answers this one when
/// its own map settles, so there is nothing for a later frame to ask again —
/// which is also why there is no pending code between this and
/// [`OCCLUSION_VALUES_READY`].
pub const OCCLUSION_VALUES_WAITING: u32 = 1;
/// The values are in.
/// [`shim::__crcbl_web_gpu_probe_occlusion_values_ptr`] and
/// [`shim::__crcbl_web_gpu_probe_occlusion_values_len`] carry them, one
/// little-endian `u64` per query.
///
/// **An empty list is this reply's only way of saying the read failed**, so a
/// `READY` of zero length is a failure rather than a success with nothing in it
/// — see [`Command::QueryResults`](crate::Command::QueryResults).
pub const OCCLUSION_VALUES_READY: u32 = 2;

/// Nothing has asked for a pass's timestamps, or there is no channel to ask
/// through.
pub const TIMESTAMP_UNASKED: u32 = 0;
/// The setup frame — a two-query timestamp set, an encoder that resets it and
/// opens a compute pass naming both queries in its descriptor, the submit, and
/// the [`query_results`](crate::StreamWriter::query_results) ask that reads them
/// — is on the stream, and its [`Reply::QueryResults`] has not arrived.
///
/// **No poll, for [`OCCLUSION_VALUES_WAITING`]'s reason**: the replayer answers
/// when its own map settles.
pub const TIMESTAMP_WAITING: u32 = 1;
/// The values are in. [`shim::__crcbl_web_gpu_probe_timestamp_ptr`] and
/// [`shim::__crcbl_web_gpu_probe_timestamp_len`] carry them — two little-endian
/// `u64`, the tick the pass opened at and the tick it closed at.
///
/// **An empty list means the read failed**, exactly as it does for
/// [`OCCLUSION_VALUES_READY`], and **two zeros mean the pass was accepted and
/// not timed**: an unwritten query resolves to zero by specification, so a
/// browser that took the descriptor and wrote nothing reads back as zeros. That
/// is the outcome this whole capability was refused over until the seam's
/// timestamps moved into the pass descriptor, so it is the outcome group AF
/// asserts against.
pub const TIMESTAMP_READY: u32 = 2;
/// The **device** opened without the browser's `timestamp-query` feature, so
/// nothing was encoded: no `GPUQuerySet` of type `'timestamp'` could exist, and
/// a frame that made an occlusion set instead would pass while proving nothing.
/// [`MSAA_UNSUPPORTED`]'s shape, and
/// [`shim::__crcbl_web_gpu_probe_timestamp_supported`] is what the device
/// reported.
pub const TIMESTAMP_UNSUPPORTED: u32 = 3;

/// Nothing has been asked, or there is no channel to ask through.
pub const CLAMP_UNASKED: u32 = 0;
/// The setup frame — two colour targets of the same size, two pipelines that
/// differ in [`depth_clamp`](crcbl_hal::PrimitiveState::depth_clamp) and in
/// nothing else, a pass into each that clears to
/// [`PROBE_CLAMP_CLEAR_BYTES`] and draws the same triangle at
/// [`PROBE_CLAMP_NDC_DEPTH`], the two copies into one buffer, the submit and the
/// request — is on the stream, and no poll has been issued.
pub const CLAMP_REQUESTED: u32 = 1;
/// A [`poll_readback`](crate::StreamWriter::poll_readback) is out and its reply
/// has not arrived.
pub const CLAMP_WAITING: u32 = 2;
/// The last poll was answered [`Pending`](crcbl_hal::ReadbackState::Pending):
/// the map has not resolved yet, so the next frame polls again.
pub const CLAMP_PENDING: u32 = 3;
/// The bytes are in. [`shim::__crcbl_web_gpu_probe_clamp_bytes_ptr`] and
/// [`shim::__crcbl_web_gpu_probe_clamp_bytes_len`] carry them — the clamped
/// target's `Rgba8Unorm` texels followed by the clipped target's, and depth
/// clamping happened exactly when the first block is
/// [`PROBE_CLAMP_DRAW_BYTES`] and the second [`PROBE_CLAMP_CLEAR_BYTES`].
pub const CLAMP_READY: u32 = 4;
/// The committed reply buffer would not decode, or answered a command nobody
/// asked; the reason is the [`DecodeError`](crate::DecodeError).
/// [`DRAW_UNDECODABLE`]'s twin.
pub const CLAMP_UNDECODABLE: u32 = 5;
/// The **device** opened without [`Features::DEPTH_CLAMP`], so nothing was
/// encoded: a `createRenderPipeline` carrying `primitive.unclippedDepth` is
/// refused on such a device, and a frame that quietly built both pipelines
/// unclamped instead would read back two identical halves and prove nothing.
/// [`MSAA_UNSUPPORTED`]'s shape, and
/// [`shim::__crcbl_web_gpu_probe_clamp_supported`] is what the device reported.
pub const CLAMP_UNSUPPORTED: u32 = 6;
/// The browser refused the clamp readback and said why: a
/// [`Reply::ReadbackFailed`] named this probe's poll. The reason is the
/// browser's own words, carried by
/// [`shim::__crcbl_web_gpu_probe_clamp_reason_ptr`] and
/// [`shim::__crcbl_web_gpu_probe_clamp_reason_len`].
///
/// **A settled code, not a step.** A readback is answered exactly once, so
/// nothing further is coming and the probe stops here instead of polling on
/// to the gate's deadline — which is what used to turn a named refusal into
/// a timeout.
pub const CLAMP_FAILED: u32 = 7;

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

/// Nothing has asked for a run of timed passes, or there is no channel to ask
/// through.
pub const PASS_SPAN_UNASKED: u32 = 0;
/// The measuring frame — a [`PROBE_PASS_SPAN_QUERIES`]-query
/// [`QueryKind::Timestamp`] set, [`PROBE_PASS_SPAN_SUBMITS`] submissions each
/// holding [`PROBE_PASS_SPAN_PASSES`] empty passes and
/// [`PROBE_PASS_SPAN_PASSES`] passes that dispatch
/// [`PROBE_PASS_SPAN_WGSL`]'s loop, and the
/// [`query_results`](crate::StreamWriter::query_results) ask that reads every
/// boundary — is on the stream, and its [`Reply::QueryResults`] has not
/// arrived.
///
/// **No poll**, for [`TIMESTAMP_WAITING`]'s reason: the replayer answers when
/// its own map settles.
pub const PASS_SPAN_WAITING: u32 = 1;
/// The ticks are in. [`shim::__crcbl_web_gpu_probe_pass_span_ptr`] and
/// [`shim::__crcbl_web_gpu_probe_pass_span_len`] carry them — one little-endian
/// `u64` per query, in the order
/// [`probe_pass_span_query`] lays them out.
///
/// **An empty list means the read failed**, exactly as it does for
/// [`TIMESTAMP_READY`].
pub const PASS_SPAN_READY: u32 = 2;
/// The **device** opened without the browser's `timestamp-query` feature, so
/// nothing was encoded — [`TIMESTAMP_UNSUPPORTED`]'s arm, on this probe's set,
/// and [`shim::__crcbl_web_gpu_probe_pass_span_supported`] is what the device
/// reported.
pub const PASS_SPAN_UNSUPPORTED: u32 = 3;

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

// The depth probe (group AA): the one gate that reads a DEPTH PLANE back out of
// the browser. Every handle it names is `8 << 32` — a generation past the
// indirect probe's `7 << 32` — so its four live resources never land in another
// probe's slot in the shared page.
//
// It is here because `Capability::DepthImageCopy` is declared supported on this
// backend and no native test can witness that: the seam suite is a native binary
// and this backend runs in a browser. A `Support::Yes` nothing exercises where it
// actually runs is a claim, and the claims this file exists to turn into evidence
// are exactly the ones whose failure looks like success — a shadow atlas that
// read back as nothing renders a frame in which every surface is lit.

/// The depth value the probe's pass clears its atlas to, and the value every
/// texel must read back as.
///
/// **Not `0.0` and not `1.0`**, which are the two numbers a depth buffer holds
/// when nothing wrote it: a clear that never happened, a copy that moved zeroes,
/// and a plane read at the wrong offset all land on one of those, and this value
/// lands on neither. Exact in `f32` by construction — it is written as an `f32`
/// literal, cleared into a `depth32float` plane that stores the float itself,
/// and copied back as those same four bytes.
pub const PROBE_DEPTH_CLEAR: f32 = 0.4275;

/// Texels across and down the depth atlas the probe clears and reads back.
///
/// [`PROBE_READBACK_SIZE`]'s figure and for a sharper reason: a `depth32float`
/// row this wide is 64 × 4 = 256 bytes, which is exactly WebGPU's `bytesPerRow`
/// alignment, so the tightly packed copy the seam sends is already the aligned
/// copy the browser requires and nothing has to pad.
pub const PROBE_DEPTH_SIZE: u32 = PROBE_READBACK_SIZE;

/// The queue the depth probe names in its command encoder. `8 << 32`.
pub const PROBE_DEPTH_QUEUE: QueueHandle = probe_handle(8 << 32);

/// The command buffer the depth probe finishes its encoder into. `8 << 32`.
pub const PROBE_DEPTH_COMMAND_BUFFER: CommandBufferHandle = probe_handle(8 << 32);

/// The in-flight readback the depth probe requests and polls. `8 << 32`.
pub const PROBE_DEPTH_READBACK: ReadbackHandle = probe_handle(8 << 32);

/// The image handle the depth probe clears and copies out of. `8 << 32`.
pub const PROBE_DEPTH_IMAGE: ImageHandle = probe_handle(8 << 32);

/// The depth atlas the probe clears — a 64×64 [`Format::D32Float`] target that
/// is both a depth-stencil attachment and a copy source, which is the shadow
/// atlas's own descriptor at the size a readback wants.
#[must_use]
pub const fn probe_depth_image_desc() -> ImageDesc<'static> {
    ImageDesc {
        label: Some("crcbl-webgpu depth image"),
        image_type: ImageType::D2,
        extent: Extent3d::d2(PROBE_DEPTH_SIZE, PROBE_DEPTH_SIZE),
        format: Format::D32Float,
        mip_levels: 1,
        samples: 1,
        usage: ImageUsage::DEPTH_STENCIL_ATTACHMENT.union(ImageUsage::TRANSFER_SRC),
    }
}

/// The image-view handle the depth probe's pass writes through. `8 << 32`.
pub const PROBE_DEPTH_IMAGE_VIEW: ImageViewHandle = probe_handle(8 << 32);

/// The view of [`probe_depth_image_desc`]'s image the pass clears.
///
/// [`ImageSubresourceRange::all`] of a depth format is
/// [`ImageAspect::DEPTH`] alone, which is what makes this a depth-only
/// attachment: the replayer reads the plane record off the view and leaves the
/// stencil load and store ops off the `GPURenderPassDepthStencilAttachment`
/// entirely, which WebGPU requires for a format with no stencil plane.
pub const PROBE_DEPTH_VIEW_DESC: ImageViewDesc<'static> = ImageViewDesc {
    label: Some("crcbl-webgpu depth view"),
    image: PROBE_DEPTH_IMAGE,
    view_type: ImageViewType::D2,
    format: Format::D32Float,
    range: ImageSubresourceRange::all(Format::D32Float),
};

/// The buffer handle the depth plane is copied into and read back from.
/// `8 << 32`.
pub const PROBE_DEPTH_BUFFER: BufferHandle = probe_handle(8 << 32);

/// The buffer the depth plane is copied into and read back from — `64 * 64 * 4`
/// bytes, one `f32` a texel.
#[must_use]
pub const fn probe_depth_buffer_desc() -> BufferDesc<'static> {
    BufferDesc {
        label: Some("crcbl-webgpu depth buffer"),
        size: (PROBE_DEPTH_SIZE as u64) * (PROBE_DEPTH_SIZE as u64) * 4,
        usage: BufferUsage::TRANSFER_DST,
        memory: MemoryLocation::HostReadback,
    }
}

/// The clear the depth pass loads with — [`PROBE_DEPTH_CLEAR`] in the depth
/// slot, and [`ClearValue`]'s own defaults everywhere else.
#[must_use]
pub const fn probe_depth_clear_value() -> ClearValue {
    ClearValue {
        color: [0.0; 4],
        depth: PROBE_DEPTH_CLEAR,
        stencil: 0,
    }
}

/// The depth-stencil attachment the probe's pass writes: the whole atlas
/// cleared and **stored**, with no colour attachment beside it.
///
/// `read_only: false` and [`StoreOp::Store`] are what make the copy afterwards
/// mean something — a discarded depth attachment leaves the plane undefined and
/// the readback then compares against whatever the driver had.
#[must_use]
pub const fn probe_depth_attachment() -> DepthStencilAttachment {
    DepthStencilAttachment {
        view: PROBE_DEPTH_IMAGE_VIEW,
        read_only: false,
        depth_load: LoadOp::Clear,
        depth_store: StoreOp::Store,
        stencil_load: LoadOp::DontCare,
        stencil_store: StoreOp::Discard,
        clear: probe_depth_clear_value(),
    }
}

/// The image→buffer copy that moves the depth plane into the readback buffer.
///
/// **[`ImageAspect::DEPTH`], and the whole subresource.** Both are requirements
/// rather than choices: WebGPU rejects a buffer↔texture copy of a depth format
/// that names `'all'`, and it permits no partial copy of one at all — the origin
/// must be zero and the extent the whole mip. Tightly packed, which at
/// [`PROBE_DEPTH_SIZE`] texels of four bytes is already a 256-aligned row.
#[must_use]
pub const fn probe_depth_copy() -> BufferImageCopy {
    BufferImageCopy {
        buffer: PROBE_DEPTH_BUFFER,
        buffer_offset: 0,
        buffer_row_length: 0,
        buffer_image_height: 0,
        image: PROBE_DEPTH_IMAGE,
        image_subresource: ImageSubresourceLayers {
            aspect: ImageAspect::DEPTH,
            mip: 0,
            base_layer: 0,
            layer_count: 1,
        },
        image_offset: Offset3d { x: 0, y: 0, z: 0 },
        image_extent: Extent3d::d2(PROBE_DEPTH_SIZE, PROBE_DEPTH_SIZE),
    }
}

// The stencil probe (group AC): the one gate that shows a SET STENCIL REFERENCE
// deciding which fragments survive. Every handle it names is `9 << 32` — a
// generation past the depth probe's `8 << 32` — so its seven live resources never
// land in another probe's slot in the shared page. It creates two images and two
// views, which the two types that carry two here distinguish by index; the
// buffer, the module, the layouts and the pipeline are each the only one of their
// kind at this generation.
//
// It is here because `Capability::StencilReference` is declared supported on this
// backend and no native test can witness that: the seam suite
// (`exercise_stencil_reference` in `crates/crcbl/tests/hal_seam_e2e.rs`) is a
// native binary and this backend runs in a browser.
//
// **THE OBSERVABLE IS A VALUE, NOT A SURVIVED CALL.** A frame that recorded
// `setStencilReference` and had it ignored raises no error anywhere — the draw
// still runs, the readback still resolves, and the only difference is which
// fragments the stencil test discarded. So the probe is built so that exactly one
// reading follows from "both references were applied" and every other way it can
// go lands somewhere else. See [`probe_stencil_pipeline_desc`] for the three
// outcomes and what each of them means.

/// The stencil value the probe's pass clears its plane to, and the value the
/// first draw's reference matches.
///
/// **Not [`stencil::INITIAL_REFERENCE`](crcbl_hal::stencil::INITIAL_REFERENCE)**,
/// which is what a fresh pass holds and the value a `stencilClearValue` that
/// never crossed would leave: a probe that cleared to zero could not tell "the
/// reference arrived" from "nothing happened and both defaults agreed".
pub const PROBE_STENCIL_CLEARED: u32 = 0x2A;

/// The reference the second draw is given — a value the cleared plane does not
/// hold, so every one of its fragments must be discarded.
pub const PROBE_STENCIL_MISS: u32 = 0x11;

/// The stencil read mask the comparison sees through — every bit, so the mask is
/// not a second reason a reference could fail to match.
pub const PROBE_STENCIL_READ_MASK: u32 = 0xFF;

/// Texels across and down the colour target the stencil probe draws into and
/// reads back. [`PROBE_READBACK_SIZE`]'s figure, for its 256-byte-row reason.
pub const PROBE_STENCIL_SIZE: u32 = PROBE_READBACK_SIZE;

/// One 8-bit channel as the `f32` a clear colour and a WGSL literal carry it as.
///
/// The probe's three colours are chosen as `Rgba8Unorm` *bytes* — that is what
/// the readback compares — and this is the one place they become floats, so the
/// clear the pass loads with and the bytes the gate asserts cannot drift apart.
const fn unorm8(byte: u8) -> f32 {
    byte as f32 / 255.0
}

/// The colour the pass clears its target to, as the bytes a `Rgba8Unorm` texel
/// holds. **The reading that means the *first* reference never took effect**:
/// neither draw survived, so both were tested against the pass's initial
/// [`stencil::INITIAL_REFERENCE`](crcbl_hal::stencil::INITIAL_REFERENCE), which
/// [`PROBE_STENCIL_CLEARED`] is deliberately not.
///
/// The three colours here are pairwise distinct as multisets, not merely as
/// tuples: no two of them are a channel permutation of each other, so a path that
/// swapped `r` and `b` on the way out cannot turn one into another. Each is a
/// mid-tone — away from `0` and `255`, which is what an untouched or saturated
/// channel reads as.
pub const PROBE_STENCIL_BACKGROUND_BYTES: [u8; 4] = [30, 90, 150, 255];

/// The colour the first draw writes. **The one reading that means both
/// references were applied**, and the only one the gate passes on.
pub const PROBE_STENCIL_FIRST_BYTES: [u8; 4] = [60, 130, 200, 255];

/// The colour the second draw writes. **The reading that means the *second*
/// reference never took effect** — either the call was dropped or the stencil
/// test is not enabled at all, and the draw that should have been discarded drew
/// over the first.
pub const PROBE_STENCIL_SECOND_BYTES: [u8; 4] = [200, 70, 110, 255];

/// The queue the stencil probe names in its command encoder. `9 << 32`.
pub const PROBE_STENCIL_QUEUE: QueueHandle = probe_handle(9 << 32);

/// The command buffer the stencil probe finishes its encoder into. `9 << 32`.
pub const PROBE_STENCIL_COMMAND_BUFFER: CommandBufferHandle = probe_handle(9 << 32);

/// The in-flight readback the stencil probe requests and polls. `9 << 32`.
pub const PROBE_STENCIL_READBACK: ReadbackHandle = probe_handle(9 << 32);

/// The colour target the stencil probe draws into and copies out of. `9 << 32`,
/// index `0`.
pub const PROBE_STENCIL_IMAGE: ImageHandle = probe_handle(9 << 32);

/// The colour target's descriptor — the draw probe's image at this generation.
#[must_use]
pub const fn probe_stencil_image_desc() -> ImageDesc<'static> {
    ImageDesc {
        label: Some("crcbl-webgpu stencil colour image"),
        image_type: ImageType::D2,
        extent: Extent3d::d2(PROBE_STENCIL_SIZE, PROBE_STENCIL_SIZE),
        format: Format::Rgba8Unorm,
        mip_levels: 1,
        samples: 1,
        usage: ImageUsage::COLOR_ATTACHMENT.union(ImageUsage::TRANSFER_SRC),
    }
}

/// The colour target's view. `9 << 32`, index `0`.
pub const PROBE_STENCIL_IMAGE_VIEW: ImageViewHandle = probe_handle(9 << 32);

/// The view of [`probe_stencil_image_desc`]'s image the pass renders into.
pub const PROBE_STENCIL_VIEW_DESC: ImageViewDesc<'static> = ImageViewDesc {
    label: Some("crcbl-webgpu stencil colour view"),
    image: PROBE_STENCIL_IMAGE,
    view_type: ImageViewType::D2,
    format: Format::Rgba8Unorm,
    range: ImageSubresourceRange::all(Format::Rgba8Unorm),
};

/// The depth-stencil target whose stencil plane the draws are tested against.
/// `9 << 32`, index `1`.
pub const PROBE_STENCIL_PLANE_IMAGE: ImageHandle = probe_handle((9 << 32) | 1);

/// The depth-stencil target's descriptor.
///
/// **[`Format::D24UnormS8Uint`], which is WebGPU's `depth24plus-stencil8`** — the
/// only stencil format in core WebGPU. Its sibling `depth32float-stencil8` is
/// behind the `depth32float-stencil8` feature, and this probe's device asks for
/// nothing optional, so a probe that named it would be refused on a conforming
/// browser. Nothing here reads the *depth* plane back, which is what makes
/// `depth24plus`'s undefined memory layout irrelevant: the plane is written and
/// tested on the GPU and never copied.
///
/// [`ImageUsage::DEPTH_STENCIL_ATTACHMENT`] alone — no `TRANSFER_SRC`, because
/// the evidence is the colour target and not the plane.
#[must_use]
pub const fn probe_stencil_plane_image_desc() -> ImageDesc<'static> {
    ImageDesc {
        label: Some("crcbl-webgpu stencil plane image"),
        image_type: ImageType::D2,
        extent: Extent3d::d2(PROBE_STENCIL_SIZE, PROBE_STENCIL_SIZE),
        format: Format::D24UnormS8Uint,
        mip_levels: 1,
        samples: 1,
        usage: ImageUsage::DEPTH_STENCIL_ATTACHMENT,
    }
}

/// The depth-stencil target's view. `9 << 32`, index `1`.
pub const PROBE_STENCIL_PLANE_VIEW: ImageViewHandle = probe_handle((9 << 32) | 1);

/// The view of [`probe_stencil_plane_image_desc`]'s image the pass attaches.
///
/// [`ImageSubresourceRange::all`] of a depth-stencil format is
/// [`ImageAspect::DEPTH`] **and** [`ImageAspect::STENCIL`], so the replayer
/// records both planes off this view and the attachment reaches WebGPU with all
/// four load and store ops — which a `depth24plus-stencil8` attachment requires
/// and a depth-only one forbids.
pub const PROBE_STENCIL_PLANE_VIEW_DESC: ImageViewDesc<'static> = ImageViewDesc {
    label: Some("crcbl-webgpu stencil plane view"),
    image: PROBE_STENCIL_PLANE_IMAGE,
    view_type: ImageViewType::D2,
    format: Format::D24UnormS8Uint,
    range: ImageSubresourceRange::all(Format::D24UnormS8Uint),
};

/// The buffer the drawn pixels are copied into and read back from. `9 << 32`.
pub const PROBE_STENCIL_BUFFER: BufferHandle = probe_handle(9 << 32);

/// The readback buffer's descriptor — `64 * 64 * 4` bytes, one `Rgba8Unorm`
/// texel per four.
#[must_use]
pub const fn probe_stencil_buffer_desc() -> BufferDesc<'static> {
    BufferDesc {
        label: Some("crcbl-webgpu stencil buffer"),
        size: (PROBE_STENCIL_SIZE as u64) * (PROBE_STENCIL_SIZE as u64) * 4,
        usage: BufferUsage::TRANSFER_DST,
        memory: MemoryLocation::HostReadback,
    }
}

/// The clear the stencil pass loads with — [`PROBE_STENCIL_BACKGROUND_BYTES`] in
/// the colour slot and [`PROBE_STENCIL_CLEARED`] in the stencil one.
///
/// The depth slot is `0.0` and inert: the pipeline's `depth_compare` is
/// [`CompareOp::Always`] and it writes no depth, so nothing here can discard a
/// fragment for a reason other than the stencil test — which is the whole point
/// of a probe whose evidence is *which* fragments survived.
#[must_use]
pub const fn probe_stencil_clear_value() -> ClearValue {
    ClearValue {
        color: [
            unorm8(PROBE_STENCIL_BACKGROUND_BYTES[0]),
            unorm8(PROBE_STENCIL_BACKGROUND_BYTES[1]),
            unorm8(PROBE_STENCIL_BACKGROUND_BYTES[2]),
            unorm8(PROBE_STENCIL_BACKGROUND_BYTES[3]),
        ],
        depth: 0.0,
        stencil: PROBE_STENCIL_CLEARED,
    }
}

/// The colour attachment the stencil pass writes — cleared to the background and
/// stored, so the copy afterwards reads what the draws left.
#[must_use]
pub const fn probe_stencil_color_attachment() -> ColorAttachment {
    ColorAttachment {
        view: PROBE_STENCIL_IMAGE_VIEW,
        resolve: None,
        load: LoadOp::Clear,
        store: StoreOp::Store,
        clear: probe_stencil_clear_value(),
    }
}

/// The depth-stencil attachment the stencil pass tests against — the plane
/// cleared to [`PROBE_STENCIL_CLEARED`].
///
/// `read_only: false` because a read-only attachment reaches WebGPU with none of
/// the four load and store ops, and the clear is what puts the known value in the
/// plane.
#[must_use]
pub const fn probe_stencil_attachment() -> DepthStencilAttachment {
    DepthStencilAttachment {
        view: PROBE_STENCIL_PLANE_VIEW,
        read_only: false,
        depth_load: LoadOp::Clear,
        depth_store: StoreOp::Discard,
        stencil_load: LoadOp::Clear,
        stencil_store: StoreOp::Store,
        clear: probe_stencil_clear_value(),
    }
}

/// The image→buffer copy that moves the drawn pixels into the readback buffer —
/// the draw probe's copy on this probe's colour target and buffer.
#[must_use]
pub const fn probe_stencil_copy() -> BufferImageCopy {
    BufferImageCopy {
        buffer: PROBE_STENCIL_BUFFER,
        buffer_offset: 0,
        buffer_row_length: 0,
        buffer_image_height: 0,
        image: PROBE_STENCIL_IMAGE,
        image_subresource: ImageSubresourceLayers {
            aspect: ImageAspect::COLOR,
            mip: 0,
            base_layer: 0,
            layer_count: 1,
        },
        image_offset: Offset3d { x: 0, y: 0, z: 0 },
        image_extent: Extent3d::d2(PROBE_STENCIL_SIZE, PROBE_STENCIL_SIZE),
    }
}

/// Two fullscreen triangles in one WGSL module, each a flat colour of its own.
///
/// **No vertex buffers**, [`PROBE_DRAW_WGSL`]'s trick: `vsMain` positions from
/// `@builtin(vertex_index)` alone and `vertex % 3u` makes vertices `3..6` the
/// same oversized triangle as `0..3`, so one draw of each range covers the whole
/// target. What differs between them is the colour, chosen by `vertex < 3u` —
/// [`PROBE_STENCIL_FIRST_BYTES`] for the first, [`PROBE_STENCIL_SECOND_BYTES`]
/// for the second — and carried to the fragment stage flat, since all three
/// vertices of a triangle agree.
///
/// **Each channel is spelled `n.0/255.0`**, the byte the readback is compared
/// against divided by the `Rgba8Unorm` maximum, rather than a decimal that would
/// have to be kept in step by hand. `the_stencil_wgsl_paints_the_colours_the_gate_asserts`
/// is what holds the string to the constants.
pub const PROBE_STENCIL_WGSL: &str = concat!(
    "struct VsOut { @builtin(position) position: vec4<f32>, ",
    "@location(0) colour: vec4<f32> }; ",
    "@vertex fn vsMain(@builtin(vertex_index) vertex: u32) -> VsOut { ",
    "var positions = array<vec2<f32>, 3>(",
    "vec2<f32>(-1.0, -1.0), vec2<f32>(3.0, -1.0), vec2<f32>(-1.0, 3.0)); ",
    "var out: VsOut; ",
    "out.position = vec4<f32>(positions[vertex % 3u], 0.0, 1.0); ",
    "out.colour = select(",
    "vec4<f32>(200.0/255.0, 70.0/255.0, 110.0/255.0, 255.0/255.0), ",
    "vec4<f32>(60.0/255.0, 130.0/255.0, 200.0/255.0, 255.0/255.0), ",
    "vertex < 3u); ",
    "return out; } ",
    "@fragment fn fsMain(in: VsOut) -> @location(0) vec4<f32> { return in.colour; }"
);

/// The shader module the stencil probe's frame creates. WGSL only, on
/// [`PROBE_GRAPHICS_SHADER_MODULE_DESC`]'s terms.
pub const PROBE_STENCIL_SHADER_MODULE_DESC: ShaderModuleDesc<'static> = ShaderModuleDesc {
    label: Some("crcbl-webgpu stencil shader"),
    spirv: &[],
    wgsl: Some(PROBE_STENCIL_WGSL),
    msl: None,
    dxil: &[],
};

/// The shader-module handle the stencil probe's pipeline names. `9 << 32`.
pub const PROBE_STENCIL_SHADER_MODULE: ShaderModuleHandle = probe_handle(9 << 32);

/// The pipeline-layout handle the stencil probe's pipeline is built against.
/// `9 << 32`.
pub const PROBE_STENCIL_PIPELINE_LAYOUT: PipelineLayoutHandle = probe_handle(9 << 32);

/// The pipeline layout the stencil probe's frame creates. **Empty** — the shaders
/// bind nothing.
pub const PROBE_STENCIL_PIPELINE_LAYOUT_DESC: PipelineLayoutDesc<'static> = PipelineLayoutDesc {
    label: Some("crcbl-webgpu stencil pipeline layout"),
    bind_group_layouts: &[],
    push_constants: None,
};

/// The graphics-pipeline handle the stencil probe binds and draws with.
/// `9 << 32`.
pub const PROBE_STENCIL_PIPELINE: GraphicsPipelineHandle = probe_handle(9 << 32);

/// The one colour target the stencil pipeline writes — opaque, so a surviving
/// fragment's colour reaches the texel exactly rather than blended with the
/// clear underneath it.
pub const PROBE_STENCIL_COLOR_TARGETS: [ColorTargetState; 1] = [ColorTargetState {
    format: Format::Rgba8Unorm,
    blend: None,
    write_mask: ColorWrites::ALL,
}];

/// Both faces of the stencil test: compare [`CompareOp::Equal`] and write
/// nothing back whatever happens.
///
/// Front and back are identical because the triangles are not culled and their
/// winding is not the subject; keeping every op [`StencilOp::Keep`](crcbl_hal::StencilOp::Keep) beside
/// `write_mask: 0` is what makes the second draw see the same plane the first
/// one did.
const PROBE_STENCIL_FACE: crcbl_hal::StencilFaceState = crcbl_hal::StencilFaceState {
    compare: CompareOp::Equal,
    fail_op: crcbl_hal::StencilOp::Keep,
    depth_fail_op: crcbl_hal::StencilOp::Keep,
    pass_op: crcbl_hal::StencilOp::Keep,
};

/// The pipeline the stencil probe binds before both of its draws.
///
/// # The three readings, and why only one of them is a pass
///
/// The plane is cleared to [`PROBE_STENCIL_CLEARED`] and this pipeline compares
/// [`CompareOp::Equal`] against it, writing nothing back. Two draws follow, in one
/// pass, with the reference set differently before each: [`PROBE_STENCIL_CLEARED`]
/// then the first triangle, [`PROBE_STENCIL_MISS`] then the second. So
///
/// * [`PROBE_STENCIL_FIRST_BYTES`] is the only reading a browser that applied
///   both values produces — the first draw passed the test, the second was
///   discarded;
/// * [`PROBE_STENCIL_SECOND_BYTES`] means the second reference never took effect,
///   so the draw that should have been discarded drew over the first;
/// * [`PROBE_STENCIL_BACKGROUND_BYTES`] means the *first* reference never took
///   effect either, so both draws were tested against the pass's initial
///   [`stencil::INITIAL_REFERENCE`](crcbl_hal::stencil::INITIAL_REFERENCE) — the
///   reading a browser that ignored `setStencilReference` outright produces.
///
/// **The order is not free to reverse.** Drawing the rejected reference first
/// would make "the stencil test is not enabled" and "both references were
/// applied" produce the same texel, because the last draw would win either way.
///
/// `depth_write: false` with [`CompareOp::Always`] keeps the depth half inert, so
/// a discarded fragment has exactly one explanation.
#[must_use]
pub const fn probe_stencil_pipeline_desc() -> GraphicsPipelineDesc<'static> {
    GraphicsPipelineDesc {
        label: Some("crcbl-webgpu stencil pipeline"),
        layout: PROBE_STENCIL_PIPELINE_LAYOUT,
        vertex: ShaderEntry {
            module: PROBE_STENCIL_SHADER_MODULE,
            entry_point: "vsMain",
        },
        fragment: Some(ShaderEntry {
            module: PROBE_STENCIL_SHADER_MODULE,
            entry_point: "fsMain",
        }),
        primitive: PrimitiveState {
            topology: PrimitiveTopology::TriangleList,
            front_face: FrontFace::Ccw,
            cull_mode: CullMode::None,
            polygon_mode: PolygonMode::Fill,
            depth_clamp: false,
        },
        depth_stencil: Some(DepthStencilState {
            format: Format::D24UnormS8Uint,
            depth_write: false,
            depth_compare: CompareOp::Always,
            stencil: Some(crcbl_hal::StencilState {
                front: PROBE_STENCIL_FACE,
                back: PROBE_STENCIL_FACE,
                read_mask: PROBE_STENCIL_READ_MASK,
                write_mask: 0,
            }),
            bias: DepthBias {
                constant: 0,
                slope_scale: 0.0,
                clamp: 0.0,
            },
        }),
        multisample: MultisampleState {
            samples: 1,
            alpha_to_coverage: false,
        },
        color_targets: &PROBE_STENCIL_COLOR_TARGETS,
    }
}

// The MSAA-resolve probe (group AD): the one gate that shows a MULTISAMPLED PASS
// RESOLVING into the single-sampled view it named. Every handle it names is
// `10 << 32` — a generation past the stencil probe's `9 << 32` — so its seven live
// resources never land in another probe's slot in the shared page. It creates two
// images, two views and two buffers, which the three types that carry two here
// distinguish by index.
//
// It is here because `Capability::MsaaResolveAttachment` is declared supported on
// this backend and no native test can witness that: the seam suite
// (`exercise_msaa_resolve` in `crates/crcbl/tests/hal_seam_e2e.rs`) is a native
// binary and this backend runs in a browser. Until this probe, every
// `ColorAttachment` this crate built anywhere carried `resolve: None`, so nothing
// on this backend had ever put a resolve view on the wire.
//
// **A CLEAR NEEDS NO PIPELINE**, which is why this probe compiles no shader at
// all — `exercise_msaa_resolve`'s reasoning exactly. A resolve is an *end-of-pass*
// operation over whatever the samples hold, and `LoadOp::Clear` puts a known value
// in every one of them without a draw. So the pass has no contents: it clears the
// multisampled target, names the single-sampled view in
// `ColorAttachment::resolve`, and ends.
//
// **THE OBSERVABLE IS A VALUE, NOT A SURVIVED CALL.** A frame whose resolve view
// was dropped raises no error anywhere — the pass runs, the copy runs, the
// readback resolves, and only the texels differ. So the resolve target is PRIMED
// with `PROBE_MSAA_POISON_BYTES` through a buffer→image copy first, and the poison
// surviving is the one reading that means the resolve was accepted and never
// performed. That is not a hypothetical: it is the bug that shipped in
// `crcbl-wgpu` once, where every colour attachment was built with
// `resolve_target: None` — no error, no log, a wrong picture.

/// How many samples the colour target this probe resolves *from* carries.
///
/// **Asked of the device, not assumed.** `Probe::request_msaa` compares this
/// against the `max_sample_count` the opened device reported and encodes nothing
/// if the device is below it, so a browser that cannot serve a 4× target leaves
/// the group unexercised rather than passing on a target it never made. What the
/// browser reports comes from `MAX_SAMPLE_COUNT` in `web/engine/gpu-replay.js`,
/// which is the specification's fixed "exactly 1 or 4" rather than a hardware
/// query — WebGPU has no limit to read a larger count from.
pub const PROBE_MSAA_SAMPLES: u32 = 4;

/// Texels across both of the probe's targets.
///
/// [`PROBE_READBACK_SIZE`]'s figure and its reason: a tightly packed
/// [`Format::Rgba8Unorm`] row this wide is exactly 256 bytes, which is the row
/// pitch `copyBufferToTexture` and `copyTextureToBuffer` both require. Every other
/// probe here picks its width the same way.
pub const PROBE_MSAA_WIDTH: u32 = PROBE_READBACK_SIZE;

/// Texels down both of them.
///
/// **More than one row**, `MSAA_RESOLVE_HEIGHT`'s reason in the native exercise:
/// a resolve that wrote only the first row of the target, or a copy that read only
/// the first row of the buffer, fails here instead of passing.
pub const PROBE_MSAA_HEIGHT: u32 = 4;

/// How many bytes one whole copy of the resolve target is.
pub const PROBE_MSAA_BYTES: u64 = (PROBE_MSAA_WIDTH as u64) * (PROBE_MSAA_HEIGHT as u64) * 4;

/// The colour the multisampled attachment is cleared to, as the bytes an
/// `Rgba8Unorm` texel holds. **The one reading that means the resolve happened.**
///
/// Three distinct mid-tone channels — away from the `0` and `255` an untouched or
/// saturated one reads as — and no permutation of [`PROBE_MSAA_POISON_BYTES`], so
/// a path that swapped `r` and `b` on the way out cannot turn one reading into the
/// other.
///
/// [`Format::Rgba8Unorm`] rather than its `-srgb` counterpart, which is what lets
/// this be an exact byte comparison like every other group here: the byte a
/// channel lands on is the byte [`probe_msaa_clear_value`] put in, with no
/// transfer function and no rounding to argue about. The native exercise resolves
/// an sRGB target instead and compares against computed levels within a
/// tolerance; group X is where an sRGB encode is what this backend is held to.
pub const PROBE_MSAA_CLEAR_BYTES: [u8; 4] = [75, 160, 115, 255];

/// What every byte of the resolve target holds **before** the pass, put there by
/// a buffer→image copy.
///
/// **The reading that means the resolve was accepted and dropped.** A fresh
/// texture's contents are undefined on this seam, so without this a backend that
/// never resolved and one that did would be told apart only by luck.
///
/// Its alpha differs from [`PROBE_MSAA_CLEAR_BYTES`]' too, so "the resolve wrote
/// the colour channels and left alpha alone" is a fourth distinguishable outcome
/// rather than a pass.
pub const PROBE_MSAA_POISON_BYTES: [u8; 4] = [165, 60, 210, 17];

/// The bytes the prime buffer is filled with — [`PROBE_MSAA_POISON_BYTES`]
/// repeated over the whole of the resolve target.
///
/// Built rather than spelled out, because [`PROBE_MSAA_BYTES`] of literals is not
/// something a reader can check by eye.
#[must_use]
pub const fn probe_msaa_prime_bytes() -> [u8; PROBE_MSAA_BYTES as usize] {
    let mut bytes = [0u8; PROBE_MSAA_BYTES as usize];
    let mut at = 0;
    while at < bytes.len() {
        bytes[at] = PROBE_MSAA_POISON_BYTES[at % PROBE_MSAA_POISON_BYTES.len()];
        at += 1;
    }
    bytes
}

/// The queue the MSAA probe names in its command encoder. `10 << 32`.
pub const PROBE_MSAA_QUEUE: QueueHandle = probe_handle(10 << 32);

/// The command buffer the MSAA probe finishes its encoder into. `10 << 32`.
pub const PROBE_MSAA_COMMAND_BUFFER: CommandBufferHandle = probe_handle(10 << 32);

/// The in-flight readback the MSAA probe requests and polls. `10 << 32`.
pub const PROBE_MSAA_READBACK: ReadbackHandle = probe_handle(10 << 32);

/// The multisampled colour target the pass clears and resolves **from**.
/// `10 << 32`, index `0`.
pub const PROBE_MSAA_IMAGE: ImageHandle = probe_handle(10 << 32);

/// The multisampled target's descriptor.
///
/// **[`ImageUsage::COLOR_ATTACHMENT`] alone.** Nothing copies this image and
/// nothing samples it — a multisampled transfer source is a usage WebGPU does not
/// have at all, and the whole point is that the single-sampled target beside it is
/// what leaves the device.
#[must_use]
pub const fn probe_msaa_image_desc() -> ImageDesc<'static> {
    ImageDesc {
        label: Some("crcbl-webgpu msaa source image"),
        image_type: ImageType::D2,
        extent: Extent3d::d2(PROBE_MSAA_WIDTH, PROBE_MSAA_HEIGHT),
        format: Format::Rgba8Unorm,
        mip_levels: 1,
        samples: PROBE_MSAA_SAMPLES,
        usage: ImageUsage::COLOR_ATTACHMENT,
    }
}

/// The single-sampled target the pass resolves **into**. `10 << 32`, index `1`.
pub const PROBE_MSAA_RESOLVE_IMAGE: ImageHandle = probe_handle((10 << 32) | 1);

/// The resolve target's descriptor.
///
/// All three usages are load-bearing and each names one step of the exercise:
/// [`ImageUsage::TRANSFER_DST`] for the prime that writes the poison,
/// [`ImageUsage::COLOR_ATTACHMENT`] because a WebGPU `resolveTarget` is an
/// attachment, and [`ImageUsage::TRANSFER_SRC`] for the copy that reads it back.
#[must_use]
pub const fn probe_msaa_resolve_image_desc() -> ImageDesc<'static> {
    ImageDesc {
        label: Some("crcbl-webgpu msaa resolve image"),
        image_type: ImageType::D2,
        extent: Extent3d::d2(PROBE_MSAA_WIDTH, PROBE_MSAA_HEIGHT),
        format: Format::Rgba8Unorm,
        mip_levels: 1,
        samples: 1,
        usage: ImageUsage::COLOR_ATTACHMENT
            .union(ImageUsage::TRANSFER_SRC)
            .union(ImageUsage::TRANSFER_DST),
    }
}

/// The view of the multisampled target the pass renders through. `10 << 32`,
/// index `0`.
pub const PROBE_MSAA_IMAGE_VIEW: ImageViewHandle = probe_handle(10 << 32);

/// The view of [`probe_msaa_image_desc`]'s image the pass attaches.
///
/// **[`ImageViewType::D2`] of a multisampled image, which nothing in this crate
/// had ever asked for.** [`ImageViewType`] has one D2 spelling and no multisampled
/// one, so a backend has to read the sample count off the image it is viewing;
/// WebGPU agrees, and `'2d'` is the only view dimension it permits of a
/// multisampled texture.
pub const PROBE_MSAA_VIEW_DESC: ImageViewDesc<'static> = ImageViewDesc {
    label: Some("crcbl-webgpu msaa source view"),
    image: PROBE_MSAA_IMAGE,
    view_type: ImageViewType::D2,
    format: Format::Rgba8Unorm,
    range: ImageSubresourceRange::all(Format::Rgba8Unorm),
};

/// The view the pass names in [`ColorAttachment::resolve`]. `10 << 32`, index `1`.
pub const PROBE_MSAA_RESOLVE_VIEW: ImageViewHandle = probe_handle((10 << 32) | 1);

/// The view of [`probe_msaa_resolve_image_desc`]'s image the resolve writes.
pub const PROBE_MSAA_RESOLVE_VIEW_DESC: ImageViewDesc<'static> = ImageViewDesc {
    label: Some("crcbl-webgpu msaa resolve view"),
    image: PROBE_MSAA_RESOLVE_IMAGE,
    view_type: ImageViewType::D2,
    format: Format::Rgba8Unorm,
    range: ImageSubresourceRange::all(Format::Rgba8Unorm),
};

/// The buffer `write_buffer` fills with the poison and the prime copies out of.
/// `10 << 32`, index `0`.
pub const PROBE_MSAA_PRIME_BUFFER: BufferHandle = probe_handle(10 << 32);

/// The prime buffer — [`BufferUsage::TRANSFER_DST`] so `queue.writeBuffer` can
/// fill it and [`BufferUsage::TRANSFER_SRC`] so the copy can read it, on the
/// device rather than host-visible because nothing maps it.
#[must_use]
pub const fn probe_msaa_prime_buffer_desc() -> BufferDesc<'static> {
    BufferDesc {
        label: Some("crcbl-webgpu msaa prime buffer"),
        size: PROBE_MSAA_BYTES,
        usage: BufferUsage::TRANSFER_SRC.union(BufferUsage::TRANSFER_DST),
        memory: MemoryLocation::DeviceLocal,
    }
}

/// The buffer the resolved texels are copied into and read back from.
/// `10 << 32`, index `1`.
pub const PROBE_MSAA_BUFFER: BufferHandle = probe_handle((10 << 32) | 1);

/// The readback buffer — the shape every readback probe here uses, at this
/// probe's size.
///
/// Its own buffer rather than the prime's, because WebGPU lets `MAP_READ` combine
/// with `COPY_DST` and nothing else: one buffer cannot both be copied out of and
/// mapped.
#[must_use]
pub const fn probe_msaa_buffer_desc() -> BufferDesc<'static> {
    BufferDesc {
        label: Some("crcbl-webgpu msaa buffer"),
        size: PROBE_MSAA_BYTES,
        usage: BufferUsage::TRANSFER_DST,
        memory: MemoryLocation::HostReadback,
    }
}

/// The clear the MSAA pass loads its multisampled attachment with —
/// [`PROBE_MSAA_CLEAR_BYTES`] as the floats a clear value carries, and
/// [`ClearValue`]'s own defaults in the slots a colour-only pass does not use.
#[must_use]
pub const fn probe_msaa_clear_value() -> ClearValue {
    ClearValue {
        color: [
            unorm8(PROBE_MSAA_CLEAR_BYTES[0]),
            unorm8(PROBE_MSAA_CLEAR_BYTES[1]),
            unorm8(PROBE_MSAA_CLEAR_BYTES[2]),
            unorm8(PROBE_MSAA_CLEAR_BYTES[3]),
        ],
        depth: 0.0,
        stencil: 0,
    }
}

/// The colour attachment that is the whole of the pass: the multisampled view
/// cleared, and the single-sampled view named as its
/// [`resolve`](ColorAttachment::resolve).
///
/// [`StoreOp::Store`] rather than [`StoreOp::Discard`], which WebGPU would also
/// accept beside a resolve: storing keeps "the samples were written" and "the
/// resolve ran" as two separate things the frame did, so a discard cannot be the
/// reason the target is empty.
#[must_use]
pub const fn probe_msaa_color_attachment() -> ColorAttachment {
    ColorAttachment {
        view: PROBE_MSAA_IMAGE_VIEW,
        resolve: Some(PROBE_MSAA_RESOLVE_VIEW),
        load: LoadOp::Clear,
        store: StoreOp::Store,
        clear: probe_msaa_clear_value(),
    }
}

/// The buffer→image copy that primes the resolve target with the poison, before
/// the pass that is supposed to overwrite all of it.
#[must_use]
pub const fn probe_msaa_prime_copy() -> BufferImageCopy {
    BufferImageCopy {
        buffer: PROBE_MSAA_PRIME_BUFFER,
        buffer_offset: 0,
        buffer_row_length: 0,
        buffer_image_height: 0,
        image: PROBE_MSAA_RESOLVE_IMAGE,
        image_subresource: ImageSubresourceLayers {
            aspect: ImageAspect::COLOR,
            mip: 0,
            base_layer: 0,
            layer_count: 1,
        },
        image_offset: Offset3d { x: 0, y: 0, z: 0 },
        image_extent: Extent3d::d2(PROBE_MSAA_WIDTH, PROBE_MSAA_HEIGHT),
    }
}

/// The image→buffer copy that moves the resolved texels out — the same copy the
/// other way round, off the same image.
#[must_use]
pub const fn probe_msaa_copy() -> BufferImageCopy {
    BufferImageCopy {
        buffer: PROBE_MSAA_BUFFER,
        buffer_offset: 0,
        buffer_row_length: 0,
        buffer_image_height: 0,
        image: PROBE_MSAA_RESOLVE_IMAGE,
        image_subresource: ImageSubresourceLayers {
            aspect: ImageAspect::COLOR,
            mip: 0,
            base_layer: 0,
            layer_count: 1,
        },
        image_offset: Offset3d { x: 0, y: 0, z: 0 },
        image_extent: Extent3d::d2(PROBE_MSAA_WIDTH, PROBE_MSAA_HEIGHT),
    }
}

// The occlusion probe (group AE): the one gate that shows a QUERY SET being
// built, recorded against and read. Every handle it names is `11 << 32` — a
// generation past the MSAA probe's `10 << 32` — so its four live resources never
// land in another probe's slot in the shared page. It creates two buffers, which
// the one type that carries two here distinguishes by index; the query set, the
// queue, the command buffer and the readback are each the only one of their kind
// at this generation.
//
// **IT IS NOW EVIDENCE FOR A DIVERGENCE ROW RATHER THAN FOR A CAPABILITY.**
// `Capability::OcclusionQuery` is declared *unsupported* on every backend as of
// 2026-09-06 — `crcbl_hal::CommandEncoder` has no begin/end query verb, so
// nothing a caller records could ever write an occlusion query, and
// `crcbl_hal::NO_OCCLUSION_QUERY_VERB` is the sentence each `create_query_set`
// refuses with. This gate is what makes that row `Unwritten` rather than an
// `ApiAbsence` on this backend: the browser really does build the set, the
// replayer really does serve every verb naming it, and a resolve really does
// land where it was told to. What is missing is only the verb, and this is the
// measurement that says so instead of the claim resting on a reading of the
// WebIDL.
//
// So the probe records the stream directly — `create_query_set` on
// `StreamWriter`, not on `WebGpuDevice`, which would refuse — and the observable
// is not a count: it is that the set exists, that the seam's verbs reach the
// browser naming it, and that a resolve of it lands where it was told to. Nor
// could a native test witness it: the seam suite
// (`exercise_query_set_creation` in `crates/crcbl/tests/hal_seam_e2e.rs`) is a
// native binary and this backend runs in a browser.
//
// **THE SENTINEL IS WHAT MAKES THE ZERO MEAN SOMETHING.** An unwritten query
// resolves to zero on the implementation this gate runs against, and zero is
// also what an untouched allocation reads as — so on its own "all zero" is the
// answer a replayer that did nothing would give. The destination is therefore
// filled with `PROBE_OCCLUSION_SENTINEL` first, and the two readings then mean
// two different things:
//
//   every byte zero        the resolve ran and overwrote the sentinel, over a
//                          set the browser really created. The only pass.
//   the sentinel survives  the resolve was dropped, or refused — a validation
//                          error is reported out of band and the copy still
//                          runs, so this is what a refused resolve looks like.
//
// **THE ZERO IS DAWN'S, NOT THE SPECIFICATION'S**, and that is worth stating
// because the gate asserts it: `gpuweb/gpuweb#1072` opened the question of
// whether resolving a never-begun query should be disallowed or should follow
// D3D12 and Metal in producing 0, and the specification's validation rules for
// `resolveQuerySet` (a 256-aligned `destinationOffset`, a `QUERY_RESOLVE`
// destination, a range inside the set) say nothing about the value. This gate
// runs under Chromium on every platform — `web/run-probe-e2e.sh` says so — so
// what it measures is one implementation's answer, and a browser that answered
// otherwise would fail here naming the value it gave rather than passing
// quietly.

/// How many queries the occlusion probe's set holds.
///
/// Thirty-two, which is [`PROBE_OCCLUSION_BYTES`] of resolved values — a
/// multiple of the 256-byte `destinationOffset` alignment WebGPU imposes, so the
/// probe could resolve at a non-zero offset without growing the buffer, and far
/// enough from `1` that a replayer creating a one-query set would be caught by
/// the length that came back.
pub const PROBE_OCCLUSION_QUERIES: u32 = 32;

/// How many bytes [`PROBE_OCCLUSION_QUERIES`] resolve to.
///
/// Eight per query — `wgpu-types`' `QUERY_SIZE`, and what
/// `GPUCommandEncoder.resolveQuerySet` writes per query for both of WebGPU's
/// query types.
pub const PROBE_OCCLUSION_BYTES: u64 = PROBE_OCCLUSION_QUERIES as u64 * 8;

/// The byte the resolve destination is filled with before the resolve.
///
/// **Not zero**, which is what an unwritten query resolves to and what an
/// untouched allocation reads as: the whole point is that a destination the
/// resolve never reached is distinguishable from one it did. Not `0xFF` either,
/// which is the other value a driver or a debug allocator is apt to poison with.
pub const PROBE_OCCLUSION_SENTINEL: u8 = 0xA7;

/// The occlusion set the probe creates, records against and reads. `11 << 32`.
pub const PROBE_OCCLUSION_SET: QuerySetHandle = probe_handle(11 << 32);

/// The set's descriptor: [`QueryKind::Occlusion`] at
/// [`PROBE_OCCLUSION_QUERIES`] queries — the kind the *browser* serves without a
/// `GPUFeatureName`, and the one `WebGpuDevice::create_query_set` refuses, which
/// is why this reaches the stream writer directly.
#[must_use]
pub const fn probe_occlusion_set_desc() -> QuerySetDesc<'static> {
    QuerySetDesc {
        label: Some("crcbl-webgpu occlusion set"),
        kind: QueryKind::Occlusion,
        count: PROBE_OCCLUSION_QUERIES,
    }
}

/// The buffer the queries resolve into. `11 << 32`, index `0`.
pub const PROBE_OCCLUSION_RESOLVE_BUFFER: BufferHandle = probe_handle(11 << 32);

/// The resolve destination's descriptor.
///
/// [`BufferUsage::QUERY_RESOLVE`] because WebGPU refuses a resolve into a buffer
/// without it — one of the two rules the replayer names rather than letting the
/// browser report out of band. [`BufferUsage::TRANSFER_DST`] so the sentinel can
/// be written into it and [`BufferUsage::TRANSFER_SRC`] so the copy can read it
/// back out; on the device rather than host-visible, because WebGPU lets
/// `MAP_READ` combine with `COPY_DST` and nothing else.
#[must_use]
pub const fn probe_occlusion_resolve_buffer_desc() -> BufferDesc<'static> {
    BufferDesc {
        label: Some("crcbl-webgpu occlusion resolve buffer"),
        size: PROBE_OCCLUSION_BYTES,
        usage: BufferUsage::QUERY_RESOLVE
            .union(BufferUsage::TRANSFER_SRC)
            .union(BufferUsage::TRANSFER_DST),
        memory: MemoryLocation::DeviceLocal,
    }
}

/// The buffer the resolved values are copied into and read back from.
/// `11 << 32`, index `1`.
pub const PROBE_OCCLUSION_BUFFER: BufferHandle = probe_handle((11 << 32) | 1);

/// The readback buffer — the shape every readback probe here uses, at this
/// probe's size.
#[must_use]
pub const fn probe_occlusion_buffer_desc() -> BufferDesc<'static> {
    BufferDesc {
        label: Some("crcbl-webgpu occlusion buffer"),
        size: PROBE_OCCLUSION_BYTES,
        usage: BufferUsage::TRANSFER_DST,
        memory: MemoryLocation::HostReadback,
    }
}

/// The sentinel, as the bytes `write_buffer` uploads into the resolve
/// destination.
#[must_use]
pub fn probe_occlusion_sentinel_bytes() -> Vec<u8> {
    vec![PROBE_OCCLUSION_SENTINEL; PROBE_OCCLUSION_BYTES as usize]
}

/// The copy that carries the resolved values into the host-readable buffer.
#[must_use]
pub const fn probe_occlusion_copy() -> BufferCopy {
    BufferCopy {
        src: PROBE_OCCLUSION_RESOLVE_BUFFER,
        src_offset: 0,
        dst: PROBE_OCCLUSION_BUFFER,
        dst_offset: 0,
        size: PROBE_OCCLUSION_BYTES,
    }
}

/// The queue the occlusion probe names in its command encoder. `11 << 32`.
pub const PROBE_OCCLUSION_QUEUE: QueueHandle = probe_handle(11 << 32);

/// The command buffer the occlusion probe finishes its encoder into. `11 << 32`.
pub const PROBE_OCCLUSION_COMMAND_BUFFER: CommandBufferHandle = probe_handle(11 << 32);

/// Queries the timestamp probe's set holds: one for each boundary of one pass.
///
/// Two, because that is what a pass takes and what the seam's
/// [`PassTimestampWrites`] names. A larger set would leave unwritten queries
/// beside the written ones, and "unwritten resolves to zero" is precisely the
/// value this probe reads a failure as — so every query in this set is one the
/// pass was asked to write.
pub const PROBE_TIMESTAMP_QUERIES: u32 = 2;

/// The timestamp set the probe creates, times a pass with, and reads. `12 << 32`.
pub const PROBE_TIMESTAMP_SET: QuerySetHandle = probe_handle(12 << 32);

/// The set's descriptor: [`QueryKind::Timestamp`], the kind that needs the
/// browser's `timestamp-query` feature, at [`PROBE_TIMESTAMP_QUERIES`] queries.
#[must_use]
pub const fn probe_timestamp_set_desc() -> QuerySetDesc<'static> {
    QuerySetDesc {
        label: Some("crcbl-webgpu timestamp set"),
        kind: QueryKind::Timestamp,
        count: PROBE_TIMESTAMP_QUERIES,
    }
}

/// The two queries the timed pass names, in its descriptor.
///
/// **The whole of what this probe is about.** WebGPU takes a timestamp nowhere
/// else, which is why the seam has no free-standing write left; these three
/// fields become `GPUComputePassDescriptor.timestampWrites`' `querySet`,
/// `beginningOfPassWriteIndex` and `endOfPassWriteIndex`.
#[must_use]
pub const fn probe_timestamp_writes() -> PassTimestampWrites {
    PassTimestampWrites {
        set: PROBE_TIMESTAMP_SET,
        beginning_of_pass: 0,
        end_of_pass: 1,
    }
}

/// The pass the two timestamps bracket.
///
/// **Empty on purpose**: a compute pass with no pipeline and no dispatch is a
/// legal WebGPU pass, and what this probe is measuring is whether the browser
/// writes the two queries at all — not how long anything took. A pass with work
/// in it would need a pipeline, a layout and a shader, none of which the claim
/// needs, and the timings a browser reports are quantised anyway.
#[must_use]
pub const fn probe_timestamp_pass_desc() -> ComputePassDesc<'static> {
    ComputePassDesc {
        label: Some("crcbl-webgpu timed pass"),
        timestamp_writes: Some(probe_timestamp_writes()),
        statistics_writes: None,
    }
}

/// The queue the timestamp probe names in its command encoder. `12 << 32`.
pub const PROBE_TIMESTAMP_QUEUE: QueueHandle = probe_handle(12 << 32);

/// The command buffer the timestamp probe finishes its encoder into. `12 << 32`.
pub const PROBE_TIMESTAMP_COMMAND_BUFFER: CommandBufferHandle = probe_handle(12 << 32);

/// The in-flight readback the occlusion probe requests and polls. `11 << 32`.
pub const PROBE_OCCLUSION_READBACK: ReadbackHandle = probe_handle(11 << 32);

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

// The depth-clamp probe (group AH): the one gate that shows DEPTH CLAMPING
// changing what a GPU produced. Every handle it names is `14 << 32` — a
// generation past the indirect-dispatch probe's `13 << 32` — so its live
// resources never land in another probe's slot in the shared page. It creates two
// images, two views and two graphics pipelines, which the three types that carry
// two here distinguish by index; the buffer, the module, the layout and the
// encoder are each the only one of their kind at this generation.
//
// It is here because `Features::DEPTH_CLAMP` is reported to callers off the
// browser's `depth-clip-control` and no other check anywhere has ever carried
// [`PrimitiveState::depth_clamp`](crcbl_hal::PrimitiveState::depth_clamp) `true`
// to a browser: [`PROBE_GRAPHICS_PIPELINE_DESC`] keeps it `false` so that it
// builds on a device without the feature, and the `true` path was driven only by
// `web/tools/gpu-replay.mjs` under node, against a stub device that records the
// descriptor it was handed. A recorded descriptor is not a clamped fragment.
//
// **THE OBSERVABLE IS A DIFFERENCE IN THE PICTURE, NOT A SURVIVED CALL.** A
// pipeline built with `unclippedDepth` and a GPU that ignores it raise no error
// anywhere — the pipeline is created, the pass runs, the readback resolves — so
// the probe draws the *same* triangle twice, at [`PROBE_CLAMP_NDC_DEPTH`], through
// two pipelines that differ in `depth_clamp` and in nothing else, into two
// targets of the same size cleared to the same colour. Depth clipping is what
// separates them: geometry past the far plane rasterises under the clamped
// pipeline and is discarded under the other, so the pair of readings is the
// claim. See [`probe_clamp_clamped_pipeline_desc`] for the four readings and
// what each of them means.

/// The clip-space `z` both draws emit, with `w` at `1.0` — so it is the NDC
/// depth too, and it is **past the far plane**, which WebGPU puts at `1.0`.
///
/// That is the whole fixture: a value inside the range would rasterise under
/// both pipelines and the probe could not tell them apart. The
/// `the_clamp_wgsl_puts_the_triangle_past_the_far_plane` test is what holds the
/// WGSL below to this number and this number to the range it must be outside.
pub const PROBE_CLAMP_NDC_DEPTH: f32 = 1.5;

/// Texels across and down each of the two colour targets. [`PROBE_READBACK_SIZE`]'s
/// figure, for its 256-byte-row reason.
pub const PROBE_CLAMP_SIZE: u32 = PROBE_READBACK_SIZE;

/// The colour both passes clear their target to.
///
/// **The reading that means the triangle was clipped away**, which is what the
/// clipped target must show and what the clamped one must not. It is not a
/// channel permutation of [`PROBE_CLAMP_DRAW_BYTES`] and its alpha differs, so no
/// swap on the way out can turn one reading into the other, and every colour
/// channel is a mid-tone — away from the `0` and `255` an untouched or saturated
/// one reads as.
pub const PROBE_CLAMP_CLEAR_BYTES: [u8; 4] = [45, 125, 85, 255];

/// The colour the fragment shader writes.
///
/// **The reading that means the triangle rasterised**, which is what the clamped
/// target must show.
pub const PROBE_CLAMP_DRAW_BYTES: [u8; 4] = [215, 95, 35, 240];

/// The queue the depth-clamp probe names in its command encoder. `14 << 32`.
pub const PROBE_CLAMP_QUEUE: QueueHandle = probe_handle(14 << 32);

/// The command buffer the depth-clamp probe finishes its encoder into.
/// `14 << 32`.
pub const PROBE_CLAMP_COMMAND_BUFFER: CommandBufferHandle = probe_handle(14 << 32);

/// The in-flight readback the depth-clamp probe requests and polls. `14 << 32`.
pub const PROBE_CLAMP_READBACK: ReadbackHandle = probe_handle(14 << 32);

/// The target the **clamped** pipeline draws into. `14 << 32`, index `0`.
pub const PROBE_CLAMP_CLAMPED_IMAGE: ImageHandle = probe_handle(14 << 32);

/// The target the **clipped** pipeline draws into. `14 << 32`, index `1`.
pub const PROBE_CLAMP_CLIPPED_IMAGE: ImageHandle = probe_handle((14 << 32) | 1);

/// Either target's descriptor — they are the same size, the same format and the
/// same usage, because the *only* difference the probe permits between the two
/// halves of its readback is the pipeline that drew them.
#[must_use]
pub const fn probe_clamp_image_desc(label: &'static str) -> ImageDesc<'static> {
    ImageDesc {
        label: Some(label),
        image_type: ImageType::D2,
        extent: Extent3d::d2(PROBE_CLAMP_SIZE, PROBE_CLAMP_SIZE),
        format: Format::Rgba8Unorm,
        mip_levels: 1,
        samples: 1,
        usage: ImageUsage::COLOR_ATTACHMENT.union(ImageUsage::TRANSFER_SRC),
    }
}

/// The clamped target's view. `14 << 32`, index `0`.
pub const PROBE_CLAMP_CLAMPED_VIEW: ImageViewHandle = probe_handle(14 << 32);

/// The clipped target's view. `14 << 32`, index `1`.
pub const PROBE_CLAMP_CLIPPED_VIEW: ImageViewHandle = probe_handle((14 << 32) | 1);

/// The view of the clamped target the first pass renders into.
pub const PROBE_CLAMP_CLAMPED_VIEW_DESC: ImageViewDesc<'static> = ImageViewDesc {
    label: Some("crcbl-webgpu clamped view"),
    image: PROBE_CLAMP_CLAMPED_IMAGE,
    view_type: ImageViewType::D2,
    format: Format::Rgba8Unorm,
    range: ImageSubresourceRange::all(Format::Rgba8Unorm),
};

/// The view of the clipped target the second pass renders into.
pub const PROBE_CLAMP_CLIPPED_VIEW_DESC: ImageViewDesc<'static> = ImageViewDesc {
    label: Some("crcbl-webgpu clipped view"),
    image: PROBE_CLAMP_CLIPPED_IMAGE,
    view_type: ImageViewType::D2,
    format: Format::Rgba8Unorm,
    range: ImageSubresourceRange::all(Format::Rgba8Unorm),
};

/// The buffer both targets are copied into and read back from. `14 << 32`.
pub const PROBE_CLAMP_BUFFER: BufferHandle = probe_handle(14 << 32);

/// How many bytes one target occupies in [`probe_clamp_buffer_desc`]'s buffer —
/// and the offset the clipped target's copy lands at, since the clamped one
/// starts at zero.
///
/// A multiple of 256 by construction, which is what `copyTextureToBuffer`
/// requires of a `bufferLayout.offset` here: [`PROBE_CLAMP_SIZE`] rows of
/// [`PROBE_CLAMP_SIZE`] `Rgba8Unorm` texels are 256-byte rows, so any whole
/// number of them is aligned.
pub const PROBE_CLAMP_BLOCK_BYTES: u64 = (PROBE_CLAMP_SIZE as u64) * (PROBE_CLAMP_SIZE as u64) * 4;

/// The readback buffer's descriptor — **both** targets, the clamped one first.
///
/// One buffer rather than two, and one readback rather than two, because the
/// evidence is the *pair*: a gate that polled two readbacks could see one land
/// and the other not, and would have to decide what a half-answer means. Here
/// there is one answer and it either holds both blocks or holds nothing.
#[must_use]
pub const fn probe_clamp_buffer_desc() -> BufferDesc<'static> {
    BufferDesc {
        label: Some("crcbl-webgpu clamp buffer"),
        size: PROBE_CLAMP_BLOCK_BYTES * 2,
        usage: BufferUsage::TRANSFER_DST,
        memory: MemoryLocation::HostReadback,
    }
}

/// The clear both passes load with — [`PROBE_CLAMP_CLEAR_BYTES`] in the colour
/// slot, and a depth and stencil slot neither pass has an attachment for.
#[must_use]
pub const fn probe_clamp_clear_value() -> ClearValue {
    ClearValue {
        color: [
            unorm8(PROBE_CLAMP_CLEAR_BYTES[0]),
            unorm8(PROBE_CLAMP_CLEAR_BYTES[1]),
            unorm8(PROBE_CLAMP_CLEAR_BYTES[2]),
            unorm8(PROBE_CLAMP_CLEAR_BYTES[3]),
        ],
        depth: 0.0,
        stencil: 0,
    }
}

/// The colour attachment a clamp pass writes — cleared to
/// [`PROBE_CLAMP_CLEAR_BYTES`] and stored, so the copy afterwards reads what the
/// draw left.
#[must_use]
pub const fn probe_clamp_color_attachment(view: ImageViewHandle) -> ColorAttachment {
    ColorAttachment {
        view,
        resolve: None,
        load: LoadOp::Clear,
        store: StoreOp::Store,
        clear: probe_clamp_clear_value(),
    }
}

/// The image→buffer copy that moves one target's texels into its block of the
/// readback buffer.
#[must_use]
pub const fn probe_clamp_copy(image: ImageHandle, buffer_offset: u64) -> BufferImageCopy {
    BufferImageCopy {
        buffer: PROBE_CLAMP_BUFFER,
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
        image_extent: Extent3d::d2(PROBE_CLAMP_SIZE, PROBE_CLAMP_SIZE),
    }
}

/// One oversized triangle, past the far plane, in a flat colour.
///
/// **No vertex buffers**, [`PROBE_DRAW_WGSL`]'s trick: `vsMain` positions from
/// `@builtin(vertex_index)` alone, and the three vertices are the oversized
/// triangle that covers the whole target rather than a fitted quad, so one draw
/// of three vertices reaches every texel.
///
/// **`w` is `1.0` and `z` is [`PROBE_CLAMP_NDC_DEPTH`]**, so the clip-space
/// depth survives the perspective divide as itself and every fragment of the
/// triangle is outside `0..=1`. Both pipelines are handed this same module —
/// what separates them is `depth_clamp` and nothing else, which is what makes
/// the two readings comparable.
///
/// **Each channel is spelled `n.0/255.0`**, the byte the readback is compared
/// against divided by the `Rgba8Unorm` maximum, rather than a decimal that would
/// have to be kept in step by hand.
/// `the_clamp_wgsl_paints_the_colour_the_gate_asserts` is what holds the string
/// to the constants, and
/// `the_clamp_wgsl_puts_the_triangle_past_the_far_plane` what holds its depth to
/// [`PROBE_CLAMP_NDC_DEPTH`].
pub const PROBE_CLAMP_WGSL: &str = concat!(
    "@vertex fn vsMain(@builtin(vertex_index) vertex: u32) -> @builtin(position) vec4<f32> { ",
    "var positions = array<vec2<f32>, 3>(",
    "vec2<f32>(-1.0, -1.0), vec2<f32>(3.0, -1.0), vec2<f32>(-1.0, 3.0)); ",
    "return vec4<f32>(positions[vertex], 1.5, 1.0); } ",
    "@fragment fn fsMain() -> @location(0) vec4<f32> { return vec4<f32>(",
    "215.0/255.0, 95.0/255.0, 35.0/255.0, 240.0/255.0); }"
);

/// The shader module the depth-clamp probe's frame creates. WGSL only, on
/// [`PROBE_GRAPHICS_SHADER_MODULE_DESC`]'s terms.
pub const PROBE_CLAMP_SHADER_MODULE_DESC: ShaderModuleDesc<'static> = ShaderModuleDesc {
    label: Some("crcbl-webgpu clamp shader"),
    spirv: &[],
    wgsl: Some(PROBE_CLAMP_WGSL),
    msl: None,
    dxil: &[],
};

/// The shader-module handle both depth-clamp pipelines name. `14 << 32`.
pub const PROBE_CLAMP_SHADER_MODULE: ShaderModuleHandle = probe_handle(14 << 32);

/// The pipeline-layout handle both depth-clamp pipelines are built against.
/// `14 << 32`.
pub const PROBE_CLAMP_PIPELINE_LAYOUT: PipelineLayoutHandle = probe_handle(14 << 32);

/// The pipeline layout the depth-clamp probe's frame creates. **Empty** — the
/// shaders bind nothing.
pub const PROBE_CLAMP_PIPELINE_LAYOUT_DESC: PipelineLayoutDesc<'static> = PipelineLayoutDesc {
    label: Some("crcbl-webgpu clamp pipeline layout"),
    bind_group_layouts: &[],
    push_constants: None,
};

/// The pipeline whose `depth_clamp` is `true`. `14 << 32`, index `0`.
pub const PROBE_CLAMP_CLAMPED_PIPELINE: GraphicsPipelineHandle = probe_handle(14 << 32);

/// The pipeline whose `depth_clamp` is `false`. `14 << 32`, index `1`.
pub const PROBE_CLAMP_CLIPPED_PIPELINE: GraphicsPipelineHandle = probe_handle((14 << 32) | 1);

/// The one colour target either depth-clamp pipeline writes — opaque, so a
/// surviving fragment's colour reaches the texel exactly rather than blended
/// with the clear underneath it.
pub const PROBE_CLAMP_COLOR_TARGETS: [ColorTargetState; 1] = [ColorTargetState {
    format: Format::Rgba8Unorm,
    blend: None,
    write_mask: ColorWrites::ALL,
}];

/// Either depth-clamp pipeline, `depth_clamp` apart.
///
/// **`depth_stencil` is `None`**, and that is a decision rather than an economy:
/// depth clipping is a rasterisation-stage test on clip coordinates and needs no
/// depth attachment to happen, while a depth test *would* be a second reason a
/// fragment could vanish — and the whole evidence here is that a fragment vanished
/// for exactly one reason. Nothing writes or reads depth, so there is no plane to
/// attach.
///
/// The rest is the shape [`PROBE_GRAPHICS_PIPELINE_DESC`] settled on: a
/// [`PrimitiveTopology::TriangleList`] with counter-clockwise winding, no culling
/// — so the oversized triangle's winding is not a second reason it could
/// disappear — and a single-sampled, unblended `Rgba8Unorm` target.
#[must_use]
const fn probe_clamp_pipeline_desc(
    label: &'static str,
    depth_clamp: bool,
) -> GraphicsPipelineDesc<'static> {
    GraphicsPipelineDesc {
        label: Some(label),
        layout: PROBE_CLAMP_PIPELINE_LAYOUT,
        vertex: ShaderEntry {
            module: PROBE_CLAMP_SHADER_MODULE,
            entry_point: "vsMain",
        },
        fragment: Some(ShaderEntry {
            module: PROBE_CLAMP_SHADER_MODULE,
            entry_point: "fsMain",
        }),
        primitive: PrimitiveState {
            topology: PrimitiveTopology::TriangleList,
            front_face: FrontFace::Ccw,
            cull_mode: CullMode::None,
            polygon_mode: PolygonMode::Fill,
            depth_clamp,
        },
        depth_stencil: None,
        multisample: MultisampleState {
            samples: 1,
            alpha_to_coverage: false,
        },
        color_targets: &PROBE_CLAMP_COLOR_TARGETS,
    }
}

/// The pipeline that keeps the triangle: `depth_clamp` is **`true`**, which the
/// replayer lowers to `primitive.unclippedDepth` and WebGPU refuses on a device
/// without `depth-clip-control`.
///
/// # The four readings, and why only one of them is a pass
///
/// Both pipelines draw [`PROBE_CLAMP_WGSL`]'s triangle at
/// [`PROBE_CLAMP_NDC_DEPTH`], past the far plane, into targets cleared to
/// [`PROBE_CLAMP_CLEAR_BYTES`]. Reading the clamped block first and the clipped
/// block second:
///
/// * **draw, clear** — the only pass. The flag reached the browser, the browser
///   disabled depth clipping for that pipeline alone, and the fragments the other
///   pipeline lost are the fragments this one kept.
/// * **clear, clear** — the flag reached nothing. Either it was dropped on the
///   wire, or the browser took `unclippedDepth` and clipped anyway; both
///   pipelines behaved as the unclamped one, which is the state this probe was
///   written to end.
/// * **draw, draw** — nothing was clipped anywhere, so the triangle is not
///   outside the depth range after all and the clamped reading means nothing.
///   That is the probe's own control failing, and it is a failure of the fixture
///   rather than of the browser.
/// * **clear, draw** — inverted: the two pipelines, the two passes or the two
///   copies were crossed, and the clamped flag is on the pipeline that was
///   supposed to be the control.
///
/// The control is not optional. Without it, a vertex shader that quietly put the
/// triangle *inside* the range would produce the draw colour whatever
/// `depth_clamp` did, and the gate would be green and worthless.
#[must_use]
pub const fn probe_clamp_clamped_pipeline_desc() -> GraphicsPipelineDesc<'static> {
    probe_clamp_pipeline_desc("crcbl-webgpu clamped pipeline", true)
}

/// The control pipeline: the one above with `depth_clamp` **`false`** and every
/// other field identical, so what separates the two readings is the flag and
/// nothing else. See [`probe_clamp_clamped_pipeline_desc`] for what the pair
/// means.
#[must_use]
pub const fn probe_clamp_clipped_pipeline_desc() -> GraphicsPipelineDesc<'static> {
    probe_clamp_pipeline_desc("crcbl-webgpu clipped pipeline", false)
}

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

// The pass-span probe (group AL): the timestamp probe's frame with MORE THAN ONE
// PASS IN IT, so that what comes back is a *distribution* of pass boundaries
// rather than the single pair group AF reads. Every handle it names is
// `18 << 32` — a generation past the BC probe's `17 << 32` — so its live
// resources never land in another probe's slot in the shared page. It creates
// one buffer, one of every other kind, and two command buffers, which the type
// that carries two here distinguishes by index.
//
// **WHY A SECOND TIMESTAMP PROBE AT ALL.** Group AF asks whether the browser
// writes the two queries a pass names, and a single pair of ticks is all that
// question needs. It cannot ask what a *difference* between two ticks means,
// because it has exactly one difference and nothing to hold it against — so
// `Features::TIMESTAMP_QUERY` is declared with no exercise anywhere showing that
// the numbers track work. This probe is the machinery for that: passes that do
// nothing and passes that dispatch a loop, timed side by side in one set.
//
// **NO NANOSECOND CONSTANT LIVES ANYWHERE IN THIS PROBE, AND THAT IS THE
// DESIGN.** What a pass's span reads as is a property of a browser's clock and
// its quantisation rather than of the work — a browser that rounds its
// timestamps for privacy reports the same frame as different numbers — so this
// side hands the raw `u64`s out and `web/tools/probe-groups.mjs`'s group AL
// compares them only with *each other*: every busy pass's span against every
// idle pass's, in the one frame that produced both. A comparison between two
// values off the same clock survives a rounding that no absolute figure would.
//
// The one number chosen from measurement is the **workgroup count**, and it is
// the caller's rather than this module's — `probe_buffer_desc`'s size is the
// same arrangement, and for the same reason: a value the gate passes in is
// evidence, and a value fixed here would be a constant checked against itself.

/// How many passes of each kind each submission holds.
///
/// Four, so that one call answers with a spread rather than a single reading:
/// the idle passes are what the granularity of this browser's clock shows up in,
/// and one of them could not show it.
pub const PROBE_PASS_SPAN_PASSES: u32 = 4;

/// How many submissions the measuring frame makes.
///
/// Two, which is the fewest that can tell "ordered inside one submission" from
/// "ordered across submissions" — the second is the claim a profiler stitching
/// frames together actually needs, and one submission cannot make it.
pub const PROBE_PASS_SPAN_SUBMITS: u32 = 2;

/// How many queries the set holds: two boundaries for each of the two kinds of
/// pass, [`PROBE_PASS_SPAN_PASSES`] of each, in each of
/// [`PROBE_PASS_SPAN_SUBMITS`] submissions.
pub const PROBE_PASS_SPAN_QUERIES: u32 = PROBE_PASS_SPAN_PASSES * 4 * PROBE_PASS_SPAN_SUBMITS;

/// Which query a pass's opening boundary is written into.
///
/// **The whole layout, in one place**, because the reader on the JS side has to
/// take the same view of the array and a second transcription of the arithmetic
/// is where the two would part. `submit` counts submissions, `busy` is `false`
/// for the empty passes and `true` for the ones that dispatch, and `pass` counts
/// within that run; the closing boundary is the query after the one this
/// answers.
///
/// The order is monotonic in encode order — every query of submission `0`
/// precedes every query of submission `1`, and within a submission the empty
/// passes precede the busy ones — which is what lets the whole array be read as
/// one sequence and asked whether it rises.
#[must_use]
pub const fn probe_pass_span_query(submit: u32, busy: bool, pass: u32) -> u32 {
    let run = submit * 2 + if busy { 1 } else { 0 };
    (run * PROBE_PASS_SPAN_PASSES + pass) * 2
}

/// The set the probe creates, times every pass with, and reads. `18 << 32`.
pub const PROBE_PASS_SPAN_SET: QuerySetHandle = probe_handle(18 << 32);

/// The set's descriptor: [`QueryKind::Timestamp`] again, at
/// [`PROBE_PASS_SPAN_QUERIES`] queries.
#[must_use]
pub const fn probe_pass_span_set_desc() -> QuerySetDesc<'static> {
    QuerySetDesc {
        label: Some("crcbl-webgpu pass-span set"),
        kind: QueryKind::Timestamp,
        count: PROBE_PASS_SPAN_QUERIES,
    }
}

/// How many `u32` slots the busy pass's storage buffer holds — one per
/// invocation of a workgroup, so every invocation has somewhere to land its
/// accumulator and the loop cannot be optimised away.
///
/// **64, matching the shader's `@workgroup_size(64)`**, as
/// [`PROBE_DISPATCH_SLOTS`] does. Invocations past the first workgroup write the
/// same slots as the first, which is a race whose value nothing reads: what the
/// buffer is for is that the loop has a destination, not what ends up in it.
pub const PROBE_PASS_SPAN_SLOTS: u32 = 64;

/// How many times each invocation goes round the shader's loop.
///
/// Fixed here rather than passed in, because the caller already has a knob on
/// the same product — `__crcbl_web_gpu_probe_pass_span` takes the workgroup
/// count — and two knobs multiplying to one number is one more than the claim
/// needs. Changing this one costs a wasm rebuild per reading and buys nothing
/// the other cannot.
pub const PROBE_PASS_SPAN_ITERATIONS: u32 = 4096;

/// The multiplier the shader's loop steps its accumulator by.
///
/// Numerical Recipes' linear congruential constants, which are here for one
/// property only: each step depends on the last, so the loop is a chain a
/// compiler cannot fold, hoist or vectorise away. Nothing reads the values.
pub const PROBE_PASS_SPAN_MULTIPLIER: u32 = 1_664_525;

/// The increment of the same step. [`PROBE_PASS_SPAN_MULTIPLIER`]'s partner.
pub const PROBE_PASS_SPAN_INCREMENT: u32 = 1_013_904_223;

/// The storage buffer the busy pass's dispatch writes. `18 << 32`.
pub const PROBE_PASS_SPAN_STORAGE_BUFFER: BufferHandle = probe_handle(18 << 32);

/// The storage buffer's descriptor: [`PROBE_PASS_SPAN_SLOTS`] `u32`s the
/// dispatch writes and nothing reads back, so [`BufferUsage::STORAGE`] alone.
#[must_use]
pub const fn probe_pass_span_storage_buffer_desc() -> BufferDesc<'static> {
    BufferDesc {
        label: Some("crcbl-webgpu pass-span storage buffer"),
        size: (PROBE_PASS_SPAN_SLOTS as u64) * 4,
        usage: BufferUsage::STORAGE,
        memory: MemoryLocation::DeviceLocal,
    }
}

/// The compute WGSL the busy pass dispatches: a dependent chain of
/// [`PROBE_PASS_SPAN_ITERATIONS`] steps per invocation, landing in the storage
/// buffer.
///
/// **The store is what makes the loop real.** Without a write nothing the loop
/// computes escapes the invocation, and a shader compiler is entitled to delete
/// the whole of it — which would leave the busy pass as empty as the idle one
/// and the measurement comparing nothing.
/// `the_pass_span_shader_writes_the_loop_it_is_timed_for` is what holds the
/// three pieces to the constants above.
pub const PROBE_PASS_SPAN_WGSL: &str = concat!(
    "@group(0) @binding(0) var<storage, read_write> out: array<u32>; ",
    "@compute @workgroup_size(64) fn main(@builtin(global_invocation_id) gid: vec3<u32>) ",
    "{ var acc: u32 = gid.x; ",
    "for (var i: u32 = 0u; i < 4096u; i = i + 1u) { acc = acc * 1664525u + 1013904223u; } ",
    "out[gid.x % 64u] = acc; }"
);

/// The shader-module handle the busy pass's pipeline names. `18 << 32`.
pub const PROBE_PASS_SPAN_SHADER_MODULE: ShaderModuleHandle = probe_handle(18 << 32);

/// The shader module the measuring frame creates, holding
/// [`PROBE_PASS_SPAN_WGSL`].
pub const PROBE_PASS_SPAN_SHADER_MODULE_DESC: ShaderModuleDesc<'static> = ShaderModuleDesc {
    label: Some("crcbl-webgpu pass-span shader"),
    spirv: &[],
    wgsl: Some(PROBE_PASS_SPAN_WGSL),
    msl: None,
    dxil: &[],
};

/// The bind-group-layout handle the busy pipeline is built against. `18 << 32`.
pub const PROBE_PASS_SPAN_BIND_GROUP_LAYOUT: BindGroupLayoutHandle = probe_handle(18 << 32);

/// The one binding the shader declares — [`PROBE_DISPATCH_BIND_GROUP_LAYOUT_ENTRIES`]'
/// entry, because it is the same `read_write` storage buffer at
/// `@group(0) @binding(0)`.
pub const PROBE_PASS_SPAN_BIND_GROUP_LAYOUT_ENTRIES: [BindGroupLayoutEntry; 1] =
    PROBE_DISPATCH_BIND_GROUP_LAYOUT_ENTRIES;

/// The bind-group layout the measuring frame creates just before the group.
pub const PROBE_PASS_SPAN_BIND_GROUP_LAYOUT_DESC: BindGroupLayoutDesc<'static> =
    BindGroupLayoutDesc {
        label: Some("crcbl-webgpu pass-span layout"),
        entries: &PROBE_PASS_SPAN_BIND_GROUP_LAYOUT_ENTRIES,
    };

/// The bind-group handle the busy pass binds at slot 0. `18 << 32`.
pub const PROBE_PASS_SPAN_BIND_GROUP: BindGroupHandle = probe_handle(18 << 32);

/// The one assignment that bind group carries: the whole of
/// [`PROBE_PASS_SPAN_STORAGE_BUFFER`] at binding 0.
pub const PROBE_PASS_SPAN_BIND_GROUP_ENTRIES: [BindGroupEntry; 1] = [BindGroupEntry {
    binding: 0,
    array_index: 0,
    resource: BindingResource::whole_buffer(PROBE_PASS_SPAN_STORAGE_BUFFER),
}];

/// The descriptor the measuring frame's `create_bind_group` asks with.
pub const PROBE_PASS_SPAN_BIND_GROUP_DESC: BindGroupDesc<'static> = BindGroupDesc {
    label: Some("crcbl-webgpu pass-span bind group"),
    layout: PROBE_PASS_SPAN_BIND_GROUP_LAYOUT,
    entries: &PROBE_PASS_SPAN_BIND_GROUP_ENTRIES,
    variable_count: None,
};

/// The pipeline-layout handle the busy pipeline is built against. `18 << 32`.
pub const PROBE_PASS_SPAN_PIPELINE_LAYOUT: PipelineLayoutHandle = probe_handle(18 << 32);

/// The one bind-group layout [`PROBE_PASS_SPAN_PIPELINE_LAYOUT_DESC`] names.
pub const PROBE_PASS_SPAN_PIPELINE_LAYOUT_BIND_GROUP_LAYOUTS: [BindGroupLayoutHandle; 1] =
    [PROBE_PASS_SPAN_BIND_GROUP_LAYOUT];

/// The pipeline layout the measuring frame creates — the one bind-group layout
/// above, no push constants.
pub const PROBE_PASS_SPAN_PIPELINE_LAYOUT_DESC: PipelineLayoutDesc<'static> = PipelineLayoutDesc {
    label: Some("crcbl-webgpu pass-span pipeline layout"),
    bind_group_layouts: &PROBE_PASS_SPAN_PIPELINE_LAYOUT_BIND_GROUP_LAYOUTS,
    push_constants: None,
};

/// The compute-pipeline handle the busy pass binds. `18 << 32`.
pub const PROBE_PASS_SPAN_PIPELINE: ComputePipelineHandle = probe_handle(18 << 32);

/// The pipeline the busy pass binds and runs, on
/// [`PROBE_DISPATCH_PIPELINE_DESC`]'s terms and with a `workgroup_size` chosen
/// to agree with the module's for the same reason.
pub const PROBE_PASS_SPAN_PIPELINE_DESC: ComputePipelineDesc<'static> = ComputePipelineDesc {
    label: Some("crcbl-webgpu pass-span pipeline"),
    layout: PROBE_PASS_SPAN_PIPELINE_LAYOUT,
    compute: ShaderEntry {
        module: PROBE_PASS_SPAN_SHADER_MODULE,
        entry_point: "main",
    },
    workgroup_size: [PROBE_PASS_SPAN_SLOTS, 1, 1],
};

/// The label every pass in the measuring frame carries.
///
/// One label for both kinds, because the difference between them is what each
/// pass *records* and not what it is called — a label that said "idle" or "busy"
/// would be this side's belief about the pass rather than the browser's report
/// of it.
pub const PROBE_PASS_SPAN_PASS_LABEL: &str = "crcbl-webgpu pass-span pass";

/// The queue the measuring frame names in its command encoders. `18 << 32`.
pub const PROBE_PASS_SPAN_QUEUE: QueueHandle = probe_handle(18 << 32);

/// The command buffer the first submission's encoder is finished into.
/// `18 << 32`, index `0`.
pub const PROBE_PASS_SPAN_COMMAND_BUFFER: CommandBufferHandle = probe_handle(18 << 32);

/// The command buffer the second submission's encoder is finished into.
/// `18 << 32`, index `1` — a distinct handle because both are live at once, in
/// the way [`PROBE_DISPATCH_HOST_BUFFER`] is distinct from
/// [`PROBE_DISPATCH_STORAGE_BUFFER`].
pub const PROBE_PASS_SPAN_COMMAND_BUFFER_SECOND: CommandBufferHandle = probe_handle((18 << 32) | 1);

/// Which command buffer submission `submit` is finished into.
#[must_use]
pub const fn probe_pass_span_command_buffer(submit: u32) -> CommandBufferHandle {
    if submit == 0 {
        PROBE_PASS_SPAN_COMMAND_BUFFER
    } else {
        PROBE_PASS_SPAN_COMMAND_BUFFER_SECOND
    }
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

/// The same exercise's **direct-read** half: the
/// [`query_results`](crate::StreamWriter::query_results) ask and the
/// [`Reply::QueryResults`] that answers it.
///
/// **A second, independent path to one answer.** The readback half above reads
/// the bytes a resolve *this probe recorded* wrote into a buffer it owns; this
/// half asks the replayer to read the same queries its own way — which on WebGPU
/// is a resolve, a copy and a map of the replayer's own making, because a
/// `GPUQuerySet` has no accessor. Two mechanisms, one set, one expected answer.
///
/// **No poll and no pending state**, unlike every readback here: the replayer
/// answers when its map settles rather than when it is asked again, so there is
/// nothing for a later frame to re-ask and nothing between `Waiting` and
/// `Ready`.
///
/// **Not [`Eq`]**, because [`Ready`](Self::Ready) holds the values.
#[derive(Clone, Debug, Default, PartialEq)]
enum OcclusionValuesProbe {
    /// Nothing has been asked, or the channel had no room.
    #[default]
    Unasked,
    /// The ask is on the stream and its answer has not arrived.
    Waiting {
        /// Sequence of the [`QueryResults`](crate::Command::QueryResults), which
        /// the reply will name.
        sequence: u64,
    },
    /// The values are in — **empty if the replayer could not serve the read**,
    /// which is the only way [`Reply::QueryResults`] can say so.
    Ready {
        /// One little-endian `u64` per query, in query order.
        bytes: Vec<u8>,
    },
}

impl OcclusionValuesProbe {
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
    /// The values are flattened to little-endian bytes rather than carried as
    /// `u64`s, so the shim hands them out through the same pointer-and-length
    /// pair every other probe here uses — and through a *defined* encoding
    /// rather than whatever a `Vec<u64>` happens to occupy.
    fn absorb(&mut self, replies: &[(u64, Reply)]) -> bool {
        let Some(waiting) = self.sequence() else {
            return false;
        };
        let Some((_, reply)) = replies.iter().find(|(sequence, _)| *sequence == waiting) else {
            return false;
        };
        let bytes = match reply {
            Reply::QueryResults { values, .. } => values
                .iter()
                .flat_map(|value| value.to_le_bytes())
                .collect(),
            // A reply of another shape naming this ask is a replayer bug; it is
            // answered exactly once either way, so this cannot go on waiting.
            _ => Vec::new(),
        };
        *self = Self::Ready { bytes };
        true
    }
}

/// A pass's two timestamps: the [`query_results`](crate::StreamWriter::query_results)
/// ask that reads them and the [`Reply::QueryResults`] that answers it.
///
/// [`OcclusionValuesProbe`]'s shape — one ask, no poll, no pending state — on a
/// [`QueryKind::Timestamp`] set. What differs is what the answer means: an
/// occlusion query nothing began legitimately resolves to zero, and a
/// **timestamp** query that resolves to zero is a query the browser never wrote.
/// So this probe's failure and its success are told apart by the values
/// themselves, which is the whole reason `Capability::TimestampQuery` was
/// refused on this backend until the seam's timestamps moved into the pass
/// descriptor: a set that could never be written is a handle a profiler would
/// fill with zeros and report as timings.
///
/// **Not [`Eq`]**, because [`Ready`](Self::Ready) holds the values.
#[derive(Clone, Debug, Default, PartialEq)]
enum TimestampProbe {
    /// Nothing has been asked, or the channel had no room.
    #[default]
    Unasked,
    /// The device opened without `timestamp-query`, so nothing was encoded.
    Unsupported,
    /// The ask is on the stream and its answer has not arrived.
    Waiting {
        /// Sequence of the [`QueryResults`](crate::Command::QueryResults), which
        /// the reply will name.
        sequence: u64,
    },
    /// The values are in — **empty if the replayer could not serve the read**,
    /// and **two zeros if it served a pass nothing timed**.
    Ready {
        /// Two little-endian `u64`: the opening tick, then the closing one.
        bytes: Vec<u8>,
    },
}

impl TimestampProbe {
    /// The sequence this is waiting on, or `None` if it is not waiting.
    const fn sequence(&self) -> Option<u64> {
        match self {
            Self::Waiting { sequence } => Some(*sequence),
            _ => None,
        }
    }

    /// Take this probe's answer out of a drained frame's replies, if it is
    /// there — [`OcclusionValuesProbe::absorb`]'s logic on this probe's
    /// sequence.
    fn absorb(&mut self, replies: &[(u64, Reply)]) -> bool {
        let Some(waiting) = self.sequence() else {
            return false;
        };
        let Some((_, reply)) = replies.iter().find(|(sequence, _)| *sequence == waiting) else {
            return false;
        };
        if let Reply::QueryResults { values, .. } = reply {
            *self = Self::Ready {
                bytes: values
                    .iter()
                    .flat_map(|value| value.to_le_bytes())
                    .collect(),
            };
            return true;
        }
        false
    }
}

/// A run of timed passes: the [`query_results`](crate::StreamWriter::query_results)
/// ask that reads every boundary and the [`Reply::QueryResults`] that answers
/// it.
///
/// [`TimestampProbe`]'s state machine on a larger set. What differs is what is
/// being read *for*: that probe asks whether the two queries were written at
/// all, and this one asks what the numbers do — across passes that did nothing,
/// passes that dispatched a loop, and a submission boundary in the middle.
///
/// **Nothing here interprets them.** The values are handed out raw and the
/// browser gate says what it makes of them, because the meaning of a difference
/// between two ticks is a property of the browser's quantisation rather than of
/// this frame.
///
/// **Not [`Eq`]**, because [`Ready`](Self::Ready) holds the values.
#[derive(Clone, Debug, Default, PartialEq)]
enum PassSpanProbe {
    /// Nothing has been asked, or the channel had no room.
    #[default]
    Unasked,
    /// The device opened without `timestamp-query`, so nothing was encoded.
    Unsupported,
    /// The ask is on the stream and its answer has not arrived.
    Waiting {
        /// Sequence of the [`QueryResults`](crate::Command::QueryResults), which
        /// the reply will name.
        sequence: u64,
    },
    /// The values are in — **empty if the replayer could not serve the read**.
    Ready {
        /// One little-endian `u64` per query, in [`probe_pass_span_query`]'s
        /// order.
        bytes: Vec<u8>,
    },
}

impl PassSpanProbe {
    /// The sequence this is waiting on, or `None` if it is not waiting.
    const fn sequence(&self) -> Option<u64> {
        match self {
            Self::Waiting { sequence } => Some(*sequence),
            _ => None,
        }
    }

    /// Take this probe's answer out of a drained frame's replies, if it is
    /// there — [`TimestampProbe::absorb`]'s logic on this probe's sequence.
    fn absorb(&mut self, replies: &[(u64, Reply)]) -> bool {
        let Some(waiting) = self.sequence() else {
            return false;
        };
        let Some((_, reply)) = replies.iter().find(|(sequence, _)| *sequence == waiting) else {
            return false;
        };
        if let Reply::QueryResults { values, .. } = reply {
            *self = Self::Ready {
                bytes: values
                    .iter()
                    .flat_map(|value| value.to_le_bytes())
                    .collect(),
            };
            return true;
        }
        false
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

    /// Encode the depth setup frame: a `depth32float` atlas and a view of it, a
    /// host buffer, a pass whose only attachment is that view cleared to
    /// [`PROBE_DEPTH_CLEAR`] and stored, and the copy of its **depth plane** out
    /// to the buffer that is read back.
    ///
    /// **One frame, many commands, no reply** —
    /// [`request_draw`](Self::request_draw)'s shape with the colour attachment
    /// replaced by a depth one and nothing drawn: the clear is the write, which
    /// is why this needs no pipeline and no shader.
    ///
    /// `false` until a device has opened, [`request_readback`](Self::request_readback)'s
    /// ordering rule — every command here is a device method.
    fn request_depth(&mut self) -> bool {
        if self.opened().is_none() {
            return false;
        }
        let Some(channel) = self.channel() else {
            return false;
        };
        let encoded = channel
            .encode(|stream| {
                stream.create_image(PROBE_DEPTH_IMAGE, &probe_depth_image_desc());
                stream.create_image_view(PROBE_DEPTH_IMAGE_VIEW, &PROBE_DEPTH_VIEW_DESC);
                stream.create_buffer(PROBE_DEPTH_BUFFER, &probe_depth_buffer_desc());
                stream.create_command_encoder(&CommandEncoderDesc {
                    label: Some("crcbl-webgpu depth encoder"),
                    queue: PROBE_DEPTH_QUEUE,
                });
                stream.begin_render_pass(&RenderPassDesc {
                    label: Some("crcbl-webgpu depth pass"),
                    color_attachments: &[],
                    depth_stencil_attachment: Some(probe_depth_attachment()),
                    render_area: Rect2d::from_size(PROBE_DEPTH_SIZE, PROBE_DEPTH_SIZE),
                    timestamp_writes: None,
                    statistics_writes: None,
                });
                stream.end_render_pass();
                stream.copy_image_to_buffer(&probe_depth_copy());
                stream.finish(PROBE_DEPTH_COMMAND_BUFFER);
                stream.submit(&SubmitInfo::new(&[PROBE_DEPTH_COMMAND_BUFFER]));
                stream.request_readback(
                    PROBE_DEPTH_READBACK,
                    &ReadbackDesc {
                        label: Some("crcbl-webgpu depth readback"),
                        buffer: PROBE_DEPTH_BUFFER,
                        offset: 0,
                        size: probe_depth_buffer_desc().size,
                        after: None,
                    },
                )
            })
            .is_some();
        if encoded {
            self.depth = ReadbackState::Requested;
        }
        encoded
    }

    /// Encode one [`poll_readback`](crate::StreamWriter::poll_readback) for the
    /// depth readback and register its wait, unless it is already waiting or
    /// ready — [`poll_draw`](Self::poll_draw)'s protocol on the depth handle.
    fn poll_depth(&mut self) -> bool {
        if !self.depth.can_poll() {
            return false;
        }
        let Some(channel) = self.channel() else {
            return false;
        };
        let Some(sequence) =
            channel.encode_awaited(|stream| stream.poll_readback(PROBE_DEPTH_READBACK))
        else {
            return false;
        };
        self.depth = ReadbackState::Waiting { sequence };
        true
    }

    /// Drain, absorb, and report where the depth readback has got to.
    fn depth_state(&mut self) -> u32 {
        if let Some(error) = self.drain() {
            self.depth = ReadbackState::Undecodable {
                reason: error.to_string(),
            };
            return DEPTH_UNDECODABLE;
        }
        match &self.depth {
            ReadbackState::Unasked => DEPTH_UNASKED,
            ReadbackState::Requested => DEPTH_REQUESTED,
            ReadbackState::Waiting { .. } => DEPTH_WAITING,
            ReadbackState::Pending => DEPTH_PENDING,
            ReadbackState::Ready { .. } => DEPTH_READY,
            ReadbackState::Failed { .. } => DEPTH_FAILED,
            ReadbackState::Undecodable { .. } => DEPTH_UNDECODABLE,
        }
    }

    /// The bytes the depth readback came back with, or an empty slice if it has
    /// not.
    fn depth_bytes(&self) -> &[u8] {
        self.depth.bytes()
    }

    /// Encode the stencil setup frame: a colour target and a
    /// `depth24plus-stencil8` one, the pipeline that compares the plane
    /// [`CompareOp::Equal`], a pass that clears both and draws twice with a
    /// **different stencil reference before each**, and the copy of the colour
    /// target out to the buffer that is read back.
    ///
    /// **One frame, many commands, no reply** — [`request_draw`](Self::request_draw)'s
    /// shape with a depth-stencil attachment added and a second draw, and the two
    /// `set_stencil_reference` commands that are the whole point: the first names
    /// [`PROBE_STENCIL_CLEARED`], which the plane holds, and the second
    /// [`PROBE_STENCIL_MISS`], which it does not. See
    /// [`probe_stencil_pipeline_desc`] for what each possible reading means.
    ///
    /// `false` until a device has opened, [`request_readback`](Self::request_readback)'s
    /// ordering rule — every command here is a device method.
    fn request_stencil(&mut self) -> bool {
        if self.opened().is_none() {
            return false;
        }
        let Some(channel) = self.channel() else {
            return false;
        };
        let encoded = channel
            .encode(|stream| {
                stream.create_image(PROBE_STENCIL_IMAGE, &probe_stencil_image_desc());
                stream.create_image_view(PROBE_STENCIL_IMAGE_VIEW, &PROBE_STENCIL_VIEW_DESC);
                stream.create_image(PROBE_STENCIL_PLANE_IMAGE, &probe_stencil_plane_image_desc());
                stream.create_image_view(PROBE_STENCIL_PLANE_VIEW, &PROBE_STENCIL_PLANE_VIEW_DESC);
                stream.create_buffer(PROBE_STENCIL_BUFFER, &probe_stencil_buffer_desc());
                stream.create_shader_module(
                    PROBE_STENCIL_SHADER_MODULE,
                    &PROBE_STENCIL_SHADER_MODULE_DESC,
                );
                stream.create_pipeline_layout(
                    PROBE_STENCIL_PIPELINE_LAYOUT,
                    &PROBE_STENCIL_PIPELINE_LAYOUT_DESC,
                );
                stream.create_graphics_pipeline(
                    PROBE_STENCIL_PIPELINE,
                    &probe_stencil_pipeline_desc(),
                );
                stream.create_command_encoder(&CommandEncoderDesc {
                    label: Some("crcbl-webgpu stencil encoder"),
                    queue: PROBE_STENCIL_QUEUE,
                });
                let attachments = [probe_stencil_color_attachment()];
                stream.begin_render_pass(&RenderPassDesc {
                    label: Some("crcbl-webgpu stencil pass"),
                    color_attachments: &attachments,
                    depth_stencil_attachment: Some(probe_stencil_attachment()),
                    render_area: Rect2d::from_size(PROBE_STENCIL_SIZE, PROBE_STENCIL_SIZE),
                    timestamp_writes: None,
                    statistics_writes: None,
                });
                // The first reference is set **before** the bind, which is the
                // seam's other claim about it: a pipeline bind does not disturb
                // the current reference. A replayer that reset it here would
                // discard both draws and come back as the background colour.
                stream.set_stencil_reference(PROBE_STENCIL_CLEARED);
                stream.bind_graphics_pipeline(PROBE_STENCIL_PIPELINE);
                stream.draw(0..3, 0..1);
                stream.set_stencil_reference(PROBE_STENCIL_MISS);
                stream.draw(3..6, 0..1);
                stream.end_render_pass();
                stream.copy_image_to_buffer(&probe_stencil_copy());
                stream.finish(PROBE_STENCIL_COMMAND_BUFFER);
                stream.submit(&SubmitInfo::new(&[PROBE_STENCIL_COMMAND_BUFFER]));
                stream.request_readback(
                    PROBE_STENCIL_READBACK,
                    &ReadbackDesc {
                        label: Some("crcbl-webgpu stencil readback"),
                        buffer: PROBE_STENCIL_BUFFER,
                        offset: 0,
                        size: probe_stencil_buffer_desc().size,
                        after: None,
                    },
                )
            })
            .is_some();
        if encoded {
            self.stencil = ReadbackState::Requested;
        }
        encoded
    }

    /// Encode one [`poll_readback`](crate::StreamWriter::poll_readback) for the
    /// stencil readback and register its wait, unless it is already waiting or
    /// ready — [`poll_draw`](Self::poll_draw)'s protocol on the stencil handle.
    fn poll_stencil(&mut self) -> bool {
        if !self.stencil.can_poll() {
            return false;
        }
        let Some(channel) = self.channel() else {
            return false;
        };
        let Some(sequence) =
            channel.encode_awaited(|stream| stream.poll_readback(PROBE_STENCIL_READBACK))
        else {
            return false;
        };
        self.stencil = ReadbackState::Waiting { sequence };
        true
    }

    /// Drain, absorb, and report where the stencil readback has got to.
    fn stencil_state(&mut self) -> u32 {
        if let Some(error) = self.drain() {
            self.stencil = ReadbackState::Undecodable {
                reason: error.to_string(),
            };
            return STENCIL_UNDECODABLE;
        }
        match &self.stencil {
            ReadbackState::Unasked => STENCIL_UNASKED,
            ReadbackState::Requested => STENCIL_REQUESTED,
            ReadbackState::Waiting { .. } => STENCIL_WAITING,
            ReadbackState::Pending => STENCIL_PENDING,
            ReadbackState::Ready { .. } => STENCIL_READY,
            ReadbackState::Failed { .. } => STENCIL_FAILED,
            ReadbackState::Undecodable { .. } => STENCIL_UNDECODABLE,
        }
    }

    /// The bytes the stencil readback came back with, or an empty slice if it
    /// has not.
    fn stencil_bytes(&self) -> &[u8] {
        self.stencil.bytes()
    }

    /// What the opened device reported as its
    /// [`max_sample_count`](crcbl_hal::Limits::max_sample_count), or `0` if no
    /// device has opened.
    ///
    /// The number [`request_msaa`](Self::request_msaa) decides on, exported so a
    /// gate that finds [`MSAA_UNSUPPORTED`] can say what the device actually
    /// reported instead of guessing why.
    fn msaa_samples(&self) -> u32 {
        self.opened().map_or(0, |caps| caps.limits.max_sample_count)
    }

    /// Encode the MSAA setup frame: a multisampled colour target and a
    /// single-sampled one, the prime that fills the second with the poison, a pass
    /// whose only content is a clear of the first **and which names the second in
    /// [`ColorAttachment::resolve`]**, and the copy of the second out to the buffer
    /// that is read back.
    ///
    /// **One frame, no pipeline, no reply** — the pass has no draws at all, for
    /// the reason the section comment above [`PROBE_MSAA_SAMPLES`] gives: a
    /// resolve is an end-of-pass operation over whatever the samples hold, and a
    /// clear puts a known value in every one of them.
    ///
    /// `false` on three counts, and the third is not a failure:
    ///
    /// * no device has opened — [`request_readback`](Self::request_readback)'s
    ///   ordering rule, since every command here is a device method;
    /// * the channel had no room, or another channel is installed;
    /// * **the device reported a `max_sample_count` below
    ///   [`PROBE_MSAA_SAMPLES`]**, which leaves the probe
    ///   [`MSAA_UNSUPPORTED`] and encodes nothing. There is no multisampled
    ///   target for a resolve to resolve from on such a device, and a frame that
    ///   quietly made a single-sampled one instead would pass while proving
    ///   nothing at all.
    fn request_msaa(&mut self) -> bool {
        let Some(caps) = self.opened() else {
            return false;
        };
        if caps.limits.max_sample_count < PROBE_MSAA_SAMPLES {
            self.msaa = GatedReadbackState::Unsupported;
            return false;
        }
        let Some(channel) = self.channel() else {
            return false;
        };
        let encoded = channel
            .encode(|stream| {
                stream.create_image(PROBE_MSAA_IMAGE, &probe_msaa_image_desc());
                stream.create_image_view(PROBE_MSAA_IMAGE_VIEW, &PROBE_MSAA_VIEW_DESC);
                stream.create_image(PROBE_MSAA_RESOLVE_IMAGE, &probe_msaa_resolve_image_desc());
                stream.create_image_view(PROBE_MSAA_RESOLVE_VIEW, &PROBE_MSAA_RESOLVE_VIEW_DESC);
                stream.create_buffer(PROBE_MSAA_PRIME_BUFFER, &probe_msaa_prime_buffer_desc());
                stream.create_buffer(PROBE_MSAA_BUFFER, &probe_msaa_buffer_desc());
                stream.write_buffer(PROBE_MSAA_PRIME_BUFFER, 0, &probe_msaa_prime_bytes());
                stream.create_command_encoder(&CommandEncoderDesc {
                    label: Some("crcbl-webgpu msaa encoder"),
                    queue: PROBE_MSAA_QUEUE,
                });
                // The prime, and it is inside the encoder rather than a queue
                // write for the ordering: `copy_buffer_to_image` and the pass that
                // overwrites what it wrote are commands of the same encoder, so
                // the poison is in the target before the resolve and cannot race
                // it.
                stream.copy_buffer_to_image(&probe_msaa_prime_copy());
                let attachments = [probe_msaa_color_attachment()];
                stream.begin_render_pass(&RenderPassDesc {
                    label: Some("crcbl-webgpu msaa resolve pass"),
                    color_attachments: &attachments,
                    depth_stencil_attachment: None,
                    render_area: Rect2d::from_size(PROBE_MSAA_WIDTH, PROBE_MSAA_HEIGHT),
                    timestamp_writes: None,
                    statistics_writes: None,
                });
                stream.end_render_pass();
                stream.copy_image_to_buffer(&probe_msaa_copy());
                stream.finish(PROBE_MSAA_COMMAND_BUFFER);
                stream.submit(&SubmitInfo::new(&[PROBE_MSAA_COMMAND_BUFFER]));
                stream.request_readback(
                    PROBE_MSAA_READBACK,
                    &ReadbackDesc {
                        label: Some("crcbl-webgpu msaa readback"),
                        buffer: PROBE_MSAA_BUFFER,
                        offset: 0,
                        size: probe_msaa_buffer_desc().size,
                        after: None,
                    },
                )
            })
            .is_some();
        if encoded {
            self.msaa = GatedReadbackState::Active(ReadbackState::Requested);
        }
        encoded
    }

    /// Encode one [`poll_readback`](crate::StreamWriter::poll_readback) for the
    /// MSAA readback and register its wait, unless it is already waiting, ready
    /// or unsupported — [`poll_draw`](Self::poll_draw)'s protocol on the MSAA
    /// handle.
    fn poll_msaa(&mut self) -> bool {
        if !self.msaa.can_poll() {
            return false;
        }
        let Some(channel) = self.channel() else {
            return false;
        };
        let Some(sequence) =
            channel.encode_awaited(|stream| stream.poll_readback(PROBE_MSAA_READBACK))
        else {
            return false;
        };
        self.msaa = GatedReadbackState::Active(ReadbackState::Waiting { sequence });
        true
    }

    /// Drain, absorb, and report where the MSAA readback has got to.
    fn msaa_state(&mut self) -> u32 {
        if let Some(error) = self.drain() {
            self.msaa = GatedReadbackState::Active(ReadbackState::Undecodable {
                reason: error.to_string(),
            });
            return MSAA_UNDECODABLE;
        }
        match &self.msaa {
            GatedReadbackState::Active(ReadbackState::Unasked) => MSAA_UNASKED,
            GatedReadbackState::Active(ReadbackState::Requested) => MSAA_REQUESTED,
            GatedReadbackState::Active(ReadbackState::Waiting { .. }) => MSAA_WAITING,
            GatedReadbackState::Active(ReadbackState::Pending) => MSAA_PENDING,
            GatedReadbackState::Active(ReadbackState::Ready { .. }) => MSAA_READY,
            GatedReadbackState::Active(ReadbackState::Failed { .. }) => MSAA_FAILED,
            GatedReadbackState::Active(ReadbackState::Undecodable { .. }) => MSAA_UNDECODABLE,
            GatedReadbackState::Unsupported => MSAA_UNSUPPORTED,
        }
    }

    /// The bytes the MSAA readback came back with, or an empty slice if it has
    /// not.
    fn msaa_bytes(&self) -> &[u8] {
        self.msaa.bytes()
    }

    /// Encode the occlusion setup frame: an occlusion query set, a resolve
    /// destination filled with [`PROBE_OCCLUSION_SENTINEL`], an encoder that
    /// resets the whole range and resolves it over that sentinel, the copy into a
    /// host-readable buffer, the submit, the readback request — **and the
    /// [`query_results`](crate::StreamWriter::query_results) ask that reads the
    /// same queries the other way**.
    ///
    /// **Both paths in one frame, and that is what makes them a pair.** They read
    /// the same set of the same queries at the same point in the stream: one
    /// through a resolve this probe recorded, one through a resolve the replayer
    /// records for itself, because a `GPUQuerySet` has no accessor. Two
    /// mechanisms disagreeing would be a finding, and issuing them a frame apart
    /// would let a reader wonder whether the set had changed in between.
    ///
    /// The reset is in there deliberately although WebGPU has no reset: the seam
    /// requires every caller to record one, so a frame that skipped it would not
    /// be the frame a caller writes. It is the documented no-op, and what it
    /// exercises is that the replayer takes it and records nothing rather than
    /// refusing the command buffer.
    ///
    /// `false` until a device has opened, [`request_readback`](Self::request_readback)'s
    /// ordering rule — every command here is a device method.
    fn request_occlusion(&mut self) -> bool {
        if self.opened().is_none() {
            return false;
        }
        let Some(channel) = self.channel() else {
            return false;
        };
        let encoded = channel
            .encode(|stream| {
                stream.create_query_set(PROBE_OCCLUSION_SET, &probe_occlusion_set_desc());
                stream.create_buffer(
                    PROBE_OCCLUSION_RESOLVE_BUFFER,
                    &probe_occlusion_resolve_buffer_desc(),
                );
                stream.create_buffer(PROBE_OCCLUSION_BUFFER, &probe_occlusion_buffer_desc());
                stream.write_buffer(
                    PROBE_OCCLUSION_RESOLVE_BUFFER,
                    0,
                    &probe_occlusion_sentinel_bytes(),
                );
                stream.create_command_encoder(&CommandEncoderDesc {
                    label: Some("crcbl-webgpu occlusion encoder"),
                    queue: PROBE_OCCLUSION_QUEUE,
                });
                stream.reset_query_set(PROBE_OCCLUSION_SET, 0..PROBE_OCCLUSION_QUERIES);
                stream.resolve_query_set(
                    PROBE_OCCLUSION_SET,
                    0..PROBE_OCCLUSION_QUERIES,
                    PROBE_OCCLUSION_RESOLVE_BUFFER,
                    0,
                );
                stream.copy_buffer_to_buffer(&probe_occlusion_copy());
                stream.finish(PROBE_OCCLUSION_COMMAND_BUFFER);
                stream.submit(&SubmitInfo::new(&[PROBE_OCCLUSION_COMMAND_BUFFER]));
                stream.request_readback(
                    PROBE_OCCLUSION_READBACK,
                    &ReadbackDesc {
                        label: Some("crcbl-webgpu occlusion readback"),
                        buffer: PROBE_OCCLUSION_BUFFER,
                        offset: 0,
                        size: PROBE_OCCLUSION_BYTES,
                        after: None,
                    },
                )
            })
            .is_some();
        if !encoded {
            return false;
        }
        self.occlusion = ReadbackState::Requested;
        // The direct read is *awaited* where everything above is fire-and-forget,
        // so it goes through `encode_awaited`: a `Reply::QueryResults` naming a
        // sequence nobody registered is refused for the whole buffer.
        let Some(channel) = self.channel() else {
            return false;
        };
        if let Some(sequence) = channel.encode_awaited(|stream| {
            stream.query_results(PROBE_OCCLUSION_SET, 0, PROBE_OCCLUSION_QUERIES)
        }) {
            self.occlusion_values = OcclusionValuesProbe::Waiting { sequence };
        }
        true
    }

    /// Encode one [`poll_readback`](crate::StreamWriter::poll_readback) for the
    /// occlusion readback and register its wait, unless it is already waiting or
    /// ready — [`poll_draw`](Self::poll_draw)'s protocol on the occlusion handle.
    ///
    /// The direct read is not polled: the replayer answers it when its own map
    /// settles, so there is nothing to ask again. See [`OcclusionValuesProbe`].
    fn poll_occlusion(&mut self) -> bool {
        if !self.occlusion.can_poll() {
            return false;
        }
        let Some(channel) = self.channel() else {
            return false;
        };
        let Some(sequence) =
            channel.encode_awaited(|stream| stream.poll_readback(PROBE_OCCLUSION_READBACK))
        else {
            return false;
        };
        self.occlusion = ReadbackState::Waiting { sequence };
        true
    }

    /// Drain, absorb, and report where the occlusion readback has got to.
    fn occlusion_state(&mut self) -> u32 {
        if let Some(error) = self.drain() {
            self.occlusion = ReadbackState::Undecodable {
                reason: error.to_string(),
            };
            return OCCLUSION_UNDECODABLE;
        }
        match &self.occlusion {
            ReadbackState::Unasked => OCCLUSION_UNASKED,
            ReadbackState::Requested => OCCLUSION_REQUESTED,
            ReadbackState::Waiting { .. } => OCCLUSION_WAITING,
            ReadbackState::Pending => OCCLUSION_PENDING,
            ReadbackState::Ready { .. } => OCCLUSION_READY,
            ReadbackState::Failed { .. } => OCCLUSION_FAILED,
            ReadbackState::Undecodable { .. } => OCCLUSION_UNDECODABLE,
        }
    }

    /// The bytes the occlusion readback came back with, or an empty slice if it
    /// has not.
    fn occlusion_bytes(&self) -> &[u8] {
        self.occlusion.bytes()
    }

    /// Drain, absorb, and report where the direct read has got to.
    ///
    /// It shares [`drain`](Self::drain) with the readback half rather than
    /// draining again, which is the module's rule: one drain per frame, dispatched
    /// to every waiter. A decode error is reported through
    /// [`occlusion_state`](Self::occlusion_state) — one channel, one reason.
    fn occlusion_values_state(&mut self) -> u32 {
        let _ = self.drain();
        match &self.occlusion_values {
            OcclusionValuesProbe::Unasked => OCCLUSION_VALUES_UNASKED,
            OcclusionValuesProbe::Waiting { .. } => OCCLUSION_VALUES_WAITING,
            OcclusionValuesProbe::Ready { .. } => OCCLUSION_VALUES_READY,
        }
    }

    /// The values the direct read came back with, as little-endian bytes, or an
    /// empty slice if it has not answered.
    fn occlusion_values_bytes(&self) -> &[u8] {
        match &self.occlusion_values {
            OcclusionValuesProbe::Ready { bytes } => bytes,
            _ => &[],
        }
    }

    /// Whether the device this page opened has the browser's `timestamp-query`.
    ///
    /// [`msaa_samples`](Self::msaa_samples)' shape: a number the *device*
    /// reported, so a probe that could not run says why rather than being
    /// silently skipped.
    fn timestamp_supported(&mut self) -> bool {
        self.opened()
            .is_some_and(|caps| caps.features.contains(Features::TIMESTAMP_QUERY))
    }

    /// Encode one timed pass and the read of the two queries it names.
    ///
    /// A two-query [`QueryKind::Timestamp`] set, an encoder that resets it, a
    /// compute pass whose descriptor names both queries, the submit, and an
    /// **awaited** [`query_results`](crate::StreamWriter::query_results) — the
    /// same awaited path the occlusion values take, and for the same reason: a
    /// `GPUQuerySet` has no accessor, so the replayer serves the read with a
    /// resolve, a copy and a map of its own.
    ///
    /// Answers `false` and encodes nothing on a device without the feature,
    /// leaving [`TimestampProbe::Unsupported`]: a set of another kind would let
    /// this pass while proving nothing about timestamps.
    fn request_timestamp(&mut self) -> bool {
        if self.opened().is_none() {
            return false;
        }
        if !self.timestamp_supported() {
            self.timestamp = TimestampProbe::Unsupported;
            return false;
        }
        let Some(channel) = self.channel() else {
            return false;
        };
        let encoded = channel
            .encode(|stream| {
                stream.create_query_set(PROBE_TIMESTAMP_SET, &probe_timestamp_set_desc());
                stream.create_command_encoder(&CommandEncoderDesc {
                    label: Some("crcbl-webgpu timestamp encoder"),
                    queue: PROBE_TIMESTAMP_QUEUE,
                });
                // Unconditional, as the seam asks of every caller: a documented
                // no-op on WebGPU and required on Vulkan.
                stream.reset_query_set(PROBE_TIMESTAMP_SET, 0..PROBE_TIMESTAMP_QUERIES);
                stream.begin_compute_pass(&probe_timestamp_pass_desc());
                stream.end_compute_pass();
                stream.finish(PROBE_TIMESTAMP_COMMAND_BUFFER);
                stream.submit(&SubmitInfo::new(&[PROBE_TIMESTAMP_COMMAND_BUFFER]))
            })
            .is_some();
        if !encoded {
            return false;
        }
        let Some(channel) = self.channel() else {
            return false;
        };
        if let Some(sequence) = channel.encode_awaited(|stream| {
            stream.query_results(PROBE_TIMESTAMP_SET, 0, PROBE_TIMESTAMP_QUERIES)
        }) {
            self.timestamp = TimestampProbe::Waiting { sequence };
        }
        true
    }

    /// Drain, absorb, and report where the timed pass's read has got to.
    ///
    /// Shares [`drain`](Self::drain) with every other probe, which is the
    /// module's rule: one drain per frame, dispatched to every waiter.
    fn timestamp_state(&mut self) -> u32 {
        let _ = self.drain();
        match &self.timestamp {
            TimestampProbe::Unasked => TIMESTAMP_UNASKED,
            TimestampProbe::Unsupported => TIMESTAMP_UNSUPPORTED,
            TimestampProbe::Waiting { .. } => TIMESTAMP_WAITING,
            TimestampProbe::Ready { .. } => TIMESTAMP_READY,
        }
    }

    /// The two ticks the timed pass reported, as little-endian bytes, or an
    /// empty slice if it has not answered.
    fn timestamp_bytes(&self) -> &[u8] {
        match &self.timestamp {
            TimestampProbe::Ready { bytes } => bytes,
            _ => &[],
        }
    }

    /// Whether the device this page opened has the browser's
    /// `depth-clip-control`.
    ///
    /// [`timestamp_supported`](Self::timestamp_supported)'s shape and its reason:
    /// a fact the *device* reported, so a probe that could not run says why
    /// rather than being silently skipped.
    fn clamp_supported(&mut self) -> bool {
        self.opened()
            .is_some_and(|caps| caps.features.contains(Features::DEPTH_CLAMP))
    }

    /// Encode the depth-clamp setup frame: two colour targets, the two pipelines
    /// that differ only in
    /// [`depth_clamp`](crcbl_hal::PrimitiveState::depth_clamp), a pass into each
    /// that clears and draws [`PROBE_CLAMP_WGSL`]'s triangle at
    /// [`PROBE_CLAMP_NDC_DEPTH`], the two copies into one buffer, and the request
    /// that reads both blocks back.
    ///
    /// **One frame, two passes, one reply** — [`request_stencil`](Self::request_stencil)'s
    /// shape with the second draw moved into a pass of its own, because the two
    /// draws must not share an attachment: what is being compared is what each
    /// pipeline left behind, and one target could only hold whichever drew last.
    ///
    /// `false` on three counts, and the third is not a failure:
    ///
    /// * no device has opened — [`request_readback`](Self::request_readback)'s
    ///   ordering rule, since every command here is a device method;
    /// * the channel had no room, or another channel is installed;
    /// * **the device opened without [`Features::DEPTH_CLAMP`]**, which leaves
    ///   the probe [`CLAMP_UNSUPPORTED`] and encodes nothing. WebGPU refuses
    ///   `primitive.unclippedDepth` on such a device, and a frame that quietly
    ///   built both pipelines unclamped instead would read back two identical
    ///   blocks and call that a pass.
    fn request_clamp(&mut self) -> bool {
        if self.opened().is_none() {
            return false;
        }
        if !self.clamp_supported() {
            self.clamp = GatedReadbackState::Unsupported;
            return false;
        }
        let Some(channel) = self.channel() else {
            return false;
        };
        let encoded = channel
            .encode(|stream| {
                stream.create_image(
                    PROBE_CLAMP_CLAMPED_IMAGE,
                    &probe_clamp_image_desc("crcbl-webgpu clamped image"),
                );
                stream.create_image_view(PROBE_CLAMP_CLAMPED_VIEW, &PROBE_CLAMP_CLAMPED_VIEW_DESC);
                stream.create_image(
                    PROBE_CLAMP_CLIPPED_IMAGE,
                    &probe_clamp_image_desc("crcbl-webgpu clipped image"),
                );
                stream.create_image_view(PROBE_CLAMP_CLIPPED_VIEW, &PROBE_CLAMP_CLIPPED_VIEW_DESC);
                stream.create_buffer(PROBE_CLAMP_BUFFER, &probe_clamp_buffer_desc());
                stream.create_shader_module(
                    PROBE_CLAMP_SHADER_MODULE,
                    &PROBE_CLAMP_SHADER_MODULE_DESC,
                );
                stream.create_pipeline_layout(
                    PROBE_CLAMP_PIPELINE_LAYOUT,
                    &PROBE_CLAMP_PIPELINE_LAYOUT_DESC,
                );
                stream.create_graphics_pipeline(
                    PROBE_CLAMP_CLAMPED_PIPELINE,
                    &probe_clamp_clamped_pipeline_desc(),
                );
                stream.create_graphics_pipeline(
                    PROBE_CLAMP_CLIPPED_PIPELINE,
                    &probe_clamp_clipped_pipeline_desc(),
                );
                stream.create_command_encoder(&CommandEncoderDesc {
                    label: Some("crcbl-webgpu clamp encoder"),
                    queue: PROBE_CLAMP_QUEUE,
                });
                let clamped = [probe_clamp_color_attachment(PROBE_CLAMP_CLAMPED_VIEW)];
                stream.begin_render_pass(&RenderPassDesc {
                    label: Some("crcbl-webgpu clamped pass"),
                    color_attachments: &clamped,
                    depth_stencil_attachment: None,
                    render_area: Rect2d::from_size(PROBE_CLAMP_SIZE, PROBE_CLAMP_SIZE),
                    timestamp_writes: None,
                    statistics_writes: None,
                });
                stream.bind_graphics_pipeline(PROBE_CLAMP_CLAMPED_PIPELINE);
                stream.draw(0..3, 0..1);
                stream.end_render_pass();
                let clipped = [probe_clamp_color_attachment(PROBE_CLAMP_CLIPPED_VIEW)];
                stream.begin_render_pass(&RenderPassDesc {
                    label: Some("crcbl-webgpu clipped pass"),
                    color_attachments: &clipped,
                    depth_stencil_attachment: None,
                    render_area: Rect2d::from_size(PROBE_CLAMP_SIZE, PROBE_CLAMP_SIZE),
                    timestamp_writes: None,
                    statistics_writes: None,
                });
                stream.bind_graphics_pipeline(PROBE_CLAMP_CLIPPED_PIPELINE);
                stream.draw(0..3, 0..1);
                stream.end_render_pass();
                // The clamped block first, so the readback's two halves are in
                // the order the gate names them.
                stream.copy_image_to_buffer(&probe_clamp_copy(PROBE_CLAMP_CLAMPED_IMAGE, 0));
                stream.copy_image_to_buffer(&probe_clamp_copy(
                    PROBE_CLAMP_CLIPPED_IMAGE,
                    PROBE_CLAMP_BLOCK_BYTES,
                ));
                stream.finish(PROBE_CLAMP_COMMAND_BUFFER);
                stream.submit(&SubmitInfo::new(&[PROBE_CLAMP_COMMAND_BUFFER]));
                stream.request_readback(
                    PROBE_CLAMP_READBACK,
                    &ReadbackDesc {
                        label: Some("crcbl-webgpu clamp readback"),
                        buffer: PROBE_CLAMP_BUFFER,
                        offset: 0,
                        size: probe_clamp_buffer_desc().size,
                        after: None,
                    },
                )
            })
            .is_some();
        if encoded {
            self.clamp = GatedReadbackState::Active(ReadbackState::Requested);
        }
        encoded
    }

    /// Encode one [`poll_readback`](crate::StreamWriter::poll_readback) for the
    /// depth-clamp readback and register its wait, unless it is already waiting,
    /// ready or unsupported — [`poll_msaa`](Self::poll_msaa)'s protocol on the
    /// clamp handle.
    fn poll_clamp(&mut self) -> bool {
        if !self.clamp.can_poll() {
            return false;
        }
        let Some(channel) = self.channel() else {
            return false;
        };
        let Some(sequence) =
            channel.encode_awaited(|stream| stream.poll_readback(PROBE_CLAMP_READBACK))
        else {
            return false;
        };
        self.clamp = GatedReadbackState::Active(ReadbackState::Waiting { sequence });
        true
    }

    /// Drain, absorb, and report where the depth-clamp readback has got to.
    fn clamp_state(&mut self) -> u32 {
        if let Some(error) = self.drain() {
            self.clamp = GatedReadbackState::Active(ReadbackState::Undecodable {
                reason: error.to_string(),
            });
            return CLAMP_UNDECODABLE;
        }
        match &self.clamp {
            GatedReadbackState::Active(ReadbackState::Unasked) => CLAMP_UNASKED,
            GatedReadbackState::Active(ReadbackState::Requested) => CLAMP_REQUESTED,
            GatedReadbackState::Active(ReadbackState::Waiting { .. }) => CLAMP_WAITING,
            GatedReadbackState::Active(ReadbackState::Pending) => CLAMP_PENDING,
            GatedReadbackState::Active(ReadbackState::Ready { .. }) => CLAMP_READY,
            GatedReadbackState::Active(ReadbackState::Failed { .. }) => CLAMP_FAILED,
            GatedReadbackState::Active(ReadbackState::Undecodable { .. }) => CLAMP_UNDECODABLE,
            GatedReadbackState::Unsupported => CLAMP_UNSUPPORTED,
        }
    }

    /// The bytes the depth-clamp readback came back with, or an empty slice if
    /// it has not.
    fn clamp_bytes(&self) -> &[u8] {
        self.clamp.bytes()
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

    /// Whether the device this page opened has the browser's `timestamp-query`.
    ///
    /// [`timestamp_supported`](Self::timestamp_supported)'s answer, read again
    /// rather than shared: the two probes ask separately so that either can be
    /// driven on its own, and neither reads as skipped when the feature is
    /// absent.
    fn pass_span_supported(&mut self) -> bool {
        self.opened()
            .is_some_and(|caps| caps.features.contains(Features::TIMESTAMP_QUERY))
    }

    /// Encode the measuring frame — [`PROBE_PASS_SPAN_SUBMITS`] submissions of
    /// [`PROBE_PASS_SPAN_PASSES`] empty passes and [`PROBE_PASS_SPAN_PASSES`]
    /// passes dispatching `workgroups` workgroups of
    /// [`PROBE_PASS_SPAN_WGSL`] — and the read of every boundary.
    ///
    /// **`workgroups` is the caller's number**, in
    /// [`request_buffer`](Self::request_buffer)'s arrangement: how much work it
    /// takes before a browser's clock resolves it is a fact about that browser,
    /// so the gate that measured one passes it in rather than reading a constant
    /// this module fixed.
    ///
    /// Re-encodable, which is what lets a caller ask again with another count:
    /// the replayer files a create over the slot its handle names, so a second
    /// ask replaces this probe's resources rather than colliding with them.
    ///
    /// Answers `false` and encodes nothing on a device without the feature,
    /// leaving [`PassSpanProbe::Unsupported`] —
    /// [`request_timestamp`](Self::request_timestamp)'s arm, for its reason.
    fn request_pass_span(&mut self, workgroups: u32) -> bool {
        if self.opened().is_none() {
            return false;
        }
        if !self.pass_span_supported() {
            self.pass_span = PassSpanProbe::Unsupported;
            return false;
        }
        let Some(channel) = self.channel() else {
            return false;
        };
        let encoded = channel
            .encode(|stream| {
                stream.create_query_set(PROBE_PASS_SPAN_SET, &probe_pass_span_set_desc());
                stream.create_buffer(
                    PROBE_PASS_SPAN_STORAGE_BUFFER,
                    &probe_pass_span_storage_buffer_desc(),
                );
                stream.create_shader_module(
                    PROBE_PASS_SPAN_SHADER_MODULE,
                    &PROBE_PASS_SPAN_SHADER_MODULE_DESC,
                );
                stream.create_bind_group_layout(
                    PROBE_PASS_SPAN_BIND_GROUP_LAYOUT,
                    &PROBE_PASS_SPAN_BIND_GROUP_LAYOUT_DESC,
                );
                stream.create_bind_group(
                    PROBE_PASS_SPAN_BIND_GROUP,
                    &PROBE_PASS_SPAN_BIND_GROUP_DESC,
                );
                stream.create_pipeline_layout(
                    PROBE_PASS_SPAN_PIPELINE_LAYOUT,
                    &PROBE_PASS_SPAN_PIPELINE_LAYOUT_DESC,
                );
                stream.create_compute_pipeline(
                    PROBE_PASS_SPAN_PIPELINE,
                    &PROBE_PASS_SPAN_PIPELINE_DESC,
                );
                let mut last = 0;
                for submit in 0..PROBE_PASS_SPAN_SUBMITS {
                    stream.create_command_encoder(&CommandEncoderDesc {
                        label: Some("crcbl-webgpu pass-span encoder"),
                        queue: PROBE_PASS_SPAN_QUEUE,
                    });
                    if submit == 0 {
                        // Unconditional, as the seam asks of every caller: a
                        // documented no-op on WebGPU and required on Vulkan.
                        // Once, because one reset covers the whole set and a
                        // second would name queries the first submission has
                        // already written.
                        stream.reset_query_set(PROBE_PASS_SPAN_SET, 0..PROBE_PASS_SPAN_QUERIES);
                    }
                    for busy in [false, true] {
                        for pass in 0..PROBE_PASS_SPAN_PASSES {
                            let opening = probe_pass_span_query(submit, busy, pass);
                            stream.begin_compute_pass(&ComputePassDesc {
                                label: Some(PROBE_PASS_SPAN_PASS_LABEL),
                                timestamp_writes: Some(PassTimestampWrites {
                                    set: PROBE_PASS_SPAN_SET,
                                    beginning_of_pass: opening,
                                    end_of_pass: opening + 1,
                                }),
                                statistics_writes: None,
                            });
                            if busy {
                                stream.bind_compute_pipeline(PROBE_PASS_SPAN_PIPELINE);
                                stream.bind_group(
                                    0,
                                    PROBE_PASS_SPAN_BIND_GROUP,
                                    &[],
                                    PROBE_PASS_SPAN_PIPELINE_LAYOUT,
                                );
                                stream.dispatch(workgroups, 1, 1);
                            }
                            stream.end_compute_pass();
                        }
                    }
                    let buffer = probe_pass_span_command_buffer(submit);
                    stream.finish(buffer);
                    last = stream.submit(&SubmitInfo::new(&[buffer]));
                }
                last
            })
            .is_some();
        if !encoded {
            return false;
        }
        let Some(channel) = self.channel() else {
            return false;
        };
        if let Some(sequence) = channel.encode_awaited(|stream| {
            stream.query_results(PROBE_PASS_SPAN_SET, 0, PROBE_PASS_SPAN_QUERIES)
        }) {
            self.pass_span = PassSpanProbe::Waiting { sequence };
        }
        true
    }

    /// Drain, absorb, and report where the measuring frame's read has got to.
    fn pass_span_state(&mut self) -> u32 {
        let _ = self.drain();
        match &self.pass_span {
            PassSpanProbe::Unasked => PASS_SPAN_UNASKED,
            PassSpanProbe::Unsupported => PASS_SPAN_UNSUPPORTED,
            PassSpanProbe::Waiting { .. } => PASS_SPAN_WAITING,
            PassSpanProbe::Ready { .. } => PASS_SPAN_READY,
        }
    }

    /// Every boundary the measuring frame recorded, as little-endian bytes, or
    /// an empty slice if it has not answered.
    fn pass_span_bytes(&self) -> &[u8] {
        match &self.pass_span {
            PassSpanProbe::Ready { bytes } => bytes,
            _ => &[],
        }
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
    pub use super::copy_chain::shim::*;
    pub use super::device::shim::*;
    pub use super::dispatch::shim::*;
    pub use super::dispatch_indirect::shim::*;
    pub use super::draw::shim::*;
    pub use super::fill::shim::*;
    pub use super::indirect_draw::shim::*;
    pub use super::pipelines::shim::*;
    pub use super::present::shim::*;
    pub use super::readback::shim::*;
    pub use super::reconfigure::shim::*;
    pub use super::resources::shim::*;
    pub use super::surface_caps::shim::*;

    /// Encode the depth setup frame — a `depth32float` atlas, a pass that clears
    /// it, the depth-plane copy, and the readback request.
    ///
    /// `1` when the frame is on the stream, `0` if no device has opened, the
    /// probe is re-entered, or another channel is installed.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_depth() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => u32::from(probe.request_depth()),
            Err(_) => 0,
        })
    }

    /// Poll the depth readback once. `1` when a poll is on the stream, `0` when
    /// there is nothing to poll for.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_depth_poll() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => u32::from(probe.poll_depth()),
            Err(_) => 0,
        })
    }

    /// Drain, and answer one of the `DEPTH_*` codes.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_depth_state() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => probe.depth_state(),
            Err(_) => super::DEPTH_UNASKED,
        })
    }

    /// Where the reason belonging to the last
    /// [`__crcbl_web_gpu_probe_depth_state`] starts — the browser's words under
    /// [`DEPTH_FAILED`](super::DEPTH_FAILED), the decode error under
    /// [`DEPTH_UNDECODABLE`](super::DEPTH_UNDECODABLE), and empty otherwise.
    /// Allocates nothing.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_depth_reason_ptr() -> *const u8 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => probe.depth.reason().as_ptr(),
            Err(_) => core::ptr::null(),
        })
    }

    /// How long that reason is, in UTF-8 bytes. Allocates nothing.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_depth_reason_len() -> u32 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => u32::try_from(probe.depth.reason().len()).unwrap_or(u32::MAX),
            Err(_) => 0,
        })
    }

    /// Where the depth plane's bytes start, once
    /// [`__crcbl_web_gpu_probe_depth_state`] answers [`super::DEPTH_READY`]. Null
    /// while it has not; the pointer is stable until the next drain.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_depth_bytes_ptr() -> *const u8 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => probe.depth_bytes().as_ptr(),
            Err(_) => core::ptr::null(),
        })
    }

    /// How many bytes [`__crcbl_web_gpu_probe_depth_bytes_ptr`] points at — the
    /// depth readback's length, or `0` if it has not answered.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_depth_bytes_len() -> u32 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => u32::try_from(probe.depth_bytes().len()).unwrap_or(u32::MAX),
            Err(_) => 0,
        })
    }

    /// Encode the stencil setup frame — two targets, the masked pipeline, a pass
    /// that draws twice with a different stencil reference before each, the copy
    /// and the readback request.
    ///
    /// `1` when the frame is on the stream, `0` if no device has opened, the
    /// probe is re-entered, or another channel is installed.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_stencil() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => u32::from(probe.request_stencil()),
            Err(_) => 0,
        })
    }

    /// Poll the stencil readback once. `1` when a poll is on the stream, `0` when
    /// there is nothing to poll for.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_stencil_poll() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => u32::from(probe.poll_stencil()),
            Err(_) => 0,
        })
    }

    /// Drain, and answer one of the `STENCIL_*` codes.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_stencil_state() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => probe.stencil_state(),
            Err(_) => super::STENCIL_UNASKED,
        })
    }

    /// Where the reason belonging to the last
    /// [`__crcbl_web_gpu_probe_stencil_state`] starts — the browser's words under
    /// [`STENCIL_FAILED`](super::STENCIL_FAILED), the decode error under
    /// [`STENCIL_UNDECODABLE`](super::STENCIL_UNDECODABLE), and empty otherwise.
    /// Allocates nothing.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_stencil_reason_ptr() -> *const u8 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => probe.stencil.reason().as_ptr(),
            Err(_) => core::ptr::null(),
        })
    }

    /// How long that reason is, in UTF-8 bytes. Allocates nothing.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_stencil_reason_len() -> u32 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => u32::try_from(probe.stencil.reason().len()).unwrap_or(u32::MAX),
            Err(_) => 0,
        })
    }

    /// Where the stencil probe's drawn pixels start, once
    /// [`__crcbl_web_gpu_probe_stencil_state`] answers
    /// [`super::STENCIL_READY`]. Null while it has not; the pointer is stable
    /// until the next drain.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_stencil_bytes_ptr() -> *const u8 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => probe.stencil_bytes().as_ptr(),
            Err(_) => core::ptr::null(),
        })
    }

    /// How many bytes [`__crcbl_web_gpu_probe_stencil_bytes_ptr`] points at — the
    /// stencil readback's length, or `0` if it has not answered.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_stencil_bytes_len() -> u32 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => u32::try_from(probe.stencil_bytes().len()).unwrap_or(u32::MAX),
            Err(_) => 0,
        })
    }

    /// What the opened device reported as its
    /// [`max_sample_count`](crcbl_hal::Limits::max_sample_count), or `0` if no
    /// device has opened.
    ///
    /// **Read before `__crcbl_web_gpu_probe_msaa`, and the reason the MSAA probe
    /// has a number of its own**: it is what says whether a
    /// [`super::MSAA_UNSUPPORTED`] is a device that cannot serve
    /// [`super::PROBE_MSAA_SAMPLES`] or a request that never happened.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_msaa_samples() -> u32 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => probe.msaa_samples(),
            Err(_) => 0,
        })
    }

    /// Encode the MSAA setup frame — the two targets, the prime, a pass that
    /// clears the multisampled one and resolves into the single-sampled one, the
    /// copy and the readback request.
    ///
    /// `1` when the frame is on the stream, `0` if no device has opened, the
    /// device reported a sample count below [`super::PROBE_MSAA_SAMPLES`], the
    /// probe is re-entered, or another channel is installed.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_msaa() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => u32::from(probe.request_msaa()),
            Err(_) => 0,
        })
    }

    /// Poll the MSAA readback once. `1` when a poll is on the stream, `0` when
    /// there is nothing to poll for.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_msaa_poll() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => u32::from(probe.poll_msaa()),
            Err(_) => 0,
        })
    }

    /// Drain, and answer one of the `MSAA_*` codes.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_msaa_state() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => probe.msaa_state(),
            Err(_) => super::MSAA_UNASKED,
        })
    }

    /// Where the reason belonging to the last
    /// [`__crcbl_web_gpu_probe_msaa_state`] starts — the browser's words under
    /// [`MSAA_FAILED`](super::MSAA_FAILED), the decode error under
    /// [`MSAA_UNDECODABLE`](super::MSAA_UNDECODABLE), and empty otherwise.
    /// Allocates nothing.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_msaa_reason_ptr() -> *const u8 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => probe.msaa.reason().as_ptr(),
            Err(_) => core::ptr::null(),
        })
    }

    /// How long that reason is, in UTF-8 bytes. Allocates nothing.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_msaa_reason_len() -> u32 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => u32::try_from(probe.msaa.reason().len()).unwrap_or(u32::MAX),
            Err(_) => 0,
        })
    }

    /// Where the resolve target's texels start, once
    /// [`__crcbl_web_gpu_probe_msaa_state`] answers [`super::MSAA_READY`]. Null
    /// while it has not; the pointer is stable until the next drain.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_msaa_bytes_ptr() -> *const u8 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => probe.msaa_bytes().as_ptr(),
            Err(_) => core::ptr::null(),
        })
    }

    /// How many bytes [`__crcbl_web_gpu_probe_msaa_bytes_ptr`] points at — the
    /// MSAA readback's length, or `0` if it has not answered.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_msaa_bytes_len() -> u32 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => u32::try_from(probe.msaa_bytes().len()).unwrap_or(u32::MAX),
            Err(_) => 0,
        })
    }

    /// Encode the occlusion setup frame — an occlusion query set, a resolve
    /// destination primed with a sentinel, the reset and the resolve, the copy,
    /// the readback request, and the direct-read ask beside it.
    ///
    /// `1` when the frame is on the stream, `0` if no device has opened, the
    /// probe is re-entered, or another channel is installed.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_occlusion() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => u32::from(probe.request_occlusion()),
            Err(_) => 0,
        })
    }

    /// Poll the occlusion readback once. `1` when a poll is on the stream, `0`
    /// when there is nothing to poll for. The direct read is never polled — the
    /// replayer answers it when its own map settles.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_occlusion_poll() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => u32::from(probe.poll_occlusion()),
            Err(_) => 0,
        })
    }

    /// Drain, and answer one of the `OCCLUSION_*` codes.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_occlusion_state() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => probe.occlusion_state(),
            Err(_) => super::OCCLUSION_UNASKED,
        })
    }

    /// Where the reason belonging to the last
    /// [`__crcbl_web_gpu_probe_occlusion_state`] starts — the browser's words under
    /// [`OCCLUSION_FAILED`](super::OCCLUSION_FAILED), the decode error under
    /// [`OCCLUSION_UNDECODABLE`](super::OCCLUSION_UNDECODABLE), and empty otherwise.
    /// Allocates nothing.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_occlusion_reason_ptr() -> *const u8 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => probe.occlusion.reason().as_ptr(),
            Err(_) => core::ptr::null(),
        })
    }

    /// How long that reason is, in UTF-8 bytes. Allocates nothing.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_occlusion_reason_len() -> u32 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => u32::try_from(probe.occlusion.reason().len()).unwrap_or(u32::MAX),
            Err(_) => 0,
        })
    }

    /// Where the resolved values start, once
    /// [`__crcbl_web_gpu_probe_occlusion_state`] answers
    /// [`super::OCCLUSION_READY`]. Null while it has not; the pointer is stable
    /// until the next drain.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_occlusion_bytes_ptr() -> *const u8 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => probe.occlusion_bytes().as_ptr(),
            Err(_) => core::ptr::null(),
        })
    }

    /// How many bytes [`__crcbl_web_gpu_probe_occlusion_bytes_ptr`] points at —
    /// the occlusion readback's length, or `0` if it has not answered.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_occlusion_bytes_len() -> u32 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => u32::try_from(probe.occlusion_bytes().len()).unwrap_or(u32::MAX),
            Err(_) => 0,
        })
    }

    /// Drain, and answer one of the `OCCLUSION_VALUES_*` codes — where the
    /// **direct read** has got to.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_occlusion_values_state() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => probe.occlusion_values_state(),
            Err(_) => super::OCCLUSION_VALUES_UNASKED,
        })
    }

    /// Where the direct read's values start, once
    /// [`__crcbl_web_gpu_probe_occlusion_values_state`] answers
    /// [`super::OCCLUSION_VALUES_READY`]. One little-endian `u64` per query.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_occlusion_values_ptr() -> *const u8 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => probe.occlusion_values_bytes().as_ptr(),
            Err(_) => core::ptr::null(),
        })
    }

    /// How many bytes [`__crcbl_web_gpu_probe_occlusion_values_ptr`] points at.
    ///
    /// **Zero is a failure rather than an empty success**: the seam never asks
    /// for no values, so an empty
    /// [`Reply::QueryResults`](crate::Reply::QueryResults) is the only way that
    /// reply can say the read could not be served.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_occlusion_values_len() -> u32 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => u32::try_from(probe.occlusion_values_bytes().len()).unwrap_or(u32::MAX),
            Err(_) => 0,
        })
    }

    /// Whether the opened device has the browser's `timestamp-query` feature,
    /// as `1` or `0`; `0` if no device has opened.
    ///
    /// **Read before `__crcbl_web_gpu_probe_timestamp`, and the reason the
    /// timestamp probe has a flag of its own** —
    /// [`__crcbl_web_gpu_probe_msaa_samples`]'s job: it is what says whether a
    /// [`super::TIMESTAMP_UNSUPPORTED`] is a device that cannot serve a
    /// timestamp set or a request that never happened.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_timestamp_supported() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => u32::from(probe.timestamp_supported()),
            Err(_) => 0,
        })
    }

    /// Encode the timed-pass frame — the two-query timestamp set, the reset, a
    /// compute pass naming both queries in its descriptor, the submit, and the
    /// read of the two queries.
    ///
    /// `1` when the frame is on the stream, `0` if no device has opened, the
    /// device has no `timestamp-query`, the probe is re-entered, or another
    /// channel is installed.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_timestamp() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => u32::from(probe.request_timestamp()),
            Err(_) => 0,
        })
    }

    /// Drain, and answer one of the `TIMESTAMP_*` codes.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_timestamp_state() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => probe.timestamp_state(),
            Err(_) => super::TIMESTAMP_UNASKED,
        })
    }

    /// Where the two ticks start, once
    /// [`__crcbl_web_gpu_probe_timestamp_state`] answers
    /// [`super::TIMESTAMP_READY`]. Null while it has not; the pointer is stable
    /// until the next drain.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_timestamp_ptr() -> *const u8 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => probe.timestamp_bytes().as_ptr(),
            Err(_) => core::ptr::null(),
        })
    }

    /// How many bytes [`__crcbl_web_gpu_probe_timestamp_ptr`] points at —
    /// sixteen once the read is answered, and **zero when the replayer could not
    /// serve it**, which is the only way [`Reply::QueryResults`](crate::Reply)
    /// says so.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_timestamp_len() -> u32 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => u32::try_from(probe.timestamp_bytes().len()).unwrap_or(u32::MAX),
            Err(_) => 0,
        })
    }

    /// Whether the device this page opened has the browser's
    /// `depth-clip-control`.
    ///
    /// **Read before `__crcbl_web_gpu_probe_clamp`, and the reason the
    /// depth-clamp probe has a flag of its own**: it is what says whether a
    /// [`super::CLAMP_UNSUPPORTED`] is a device that withheld the feature or a
    /// request that never happened. `0` before a device opens.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_clamp_supported() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => u32::from(probe.clamp_supported()),
            Err(_) => 0,
        })
    }

    /// Encode the depth-clamp setup frame — the two targets, the two pipelines
    /// that differ only in `depth_clamp`, a pass into each that draws the same
    /// triangle past the far plane, the two copies, the submit and the readback
    /// request.
    ///
    /// `1` when the frame is on the stream, `0` if no device has opened, the
    /// device opened without `depth-clip-control`, the probe is re-entered, or
    /// another channel is installed.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_clamp() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => u32::from(probe.request_clamp()),
            Err(_) => 0,
        })
    }

    /// Poll the depth-clamp readback once. `1` when a poll is on the stream, `0`
    /// when there is nothing to poll for.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_clamp_poll() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => u32::from(probe.poll_clamp()),
            Err(_) => 0,
        })
    }

    /// Drain, and answer one of the `CLAMP_*` codes.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_clamp_state() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => probe.clamp_state(),
            Err(_) => super::CLAMP_UNASKED,
        })
    }

    /// Where the reason belonging to the last
    /// [`__crcbl_web_gpu_probe_clamp_state`] starts — the browser's words under
    /// [`CLAMP_FAILED`](super::CLAMP_FAILED), the decode error under
    /// [`CLAMP_UNDECODABLE`](super::CLAMP_UNDECODABLE), and empty otherwise.
    /// Allocates nothing.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_clamp_reason_ptr() -> *const u8 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => probe.clamp.reason().as_ptr(),
            Err(_) => core::ptr::null(),
        })
    }

    /// How long that reason is, in UTF-8 bytes. Allocates nothing.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_clamp_reason_len() -> u32 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => u32::try_from(probe.clamp.reason().len()).unwrap_or(u32::MAX),
            Err(_) => 0,
        })
    }

    /// Where the two targets' texels start, once
    /// [`__crcbl_web_gpu_probe_clamp_state`] answers [`super::CLAMP_READY`] —
    /// the clamped target's block first. Null while it has not; the pointer is
    /// stable until the next drain.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_clamp_bytes_ptr() -> *const u8 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => probe.clamp_bytes().as_ptr(),
            Err(_) => core::ptr::null(),
        })
    }

    /// How many bytes [`__crcbl_web_gpu_probe_clamp_bytes_ptr`] points at — the
    /// depth-clamp readback's length, or `0` if it has not answered.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_clamp_bytes_len() -> u32 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => u32::try_from(probe.clamp_bytes().len()).unwrap_or(u32::MAX),
            Err(_) => 0,
        })
    }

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

    /// Whether the opened device has the browser's `timestamp-query` feature,
    /// as `1` or `0`; `0` if no device has opened.
    ///
    /// [`__crcbl_web_gpu_probe_timestamp_supported`]'s job for this probe's set:
    /// it is what says whether a [`super::PASS_SPAN_UNSUPPORTED`] is a device
    /// that cannot serve a timestamp set or a request that never happened.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_pass_span_supported() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => u32::from(probe.pass_span_supported()),
            Err(_) => 0,
        })
    }

    /// Encode the measuring frame — two submissions of empty passes and passes
    /// dispatching `workgroups` workgroups of the pass-span shader, every one
    /// timed through its own descriptor — and the read of every boundary.
    ///
    /// **`workgroups` is the caller's number**, the way
    /// [`__crcbl_web_gpu_probe_buffer`]'s size is: how much work it takes before
    /// a browser's clock resolves it is a fact about that browser, so the gate
    /// that measured one passes it in. Calling again with another count is
    /// supported and replaces the last answer, so read
    /// [`__crcbl_web_gpu_probe_pass_span_state`] to
    /// [`super::PASS_SPAN_READY`] before asking again.
    ///
    /// `1` when the frame is on the stream, `0` if no device has opened, the
    /// device has no `timestamp-query`, the probe is re-entered, or another
    /// channel is installed.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_pass_span(workgroups: u32) -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => u32::from(probe.request_pass_span(workgroups)),
            Err(_) => 0,
        })
    }

    /// Drain, and answer one of the `PASS_SPAN_*` codes.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_pass_span_state() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => probe.pass_span_state(),
            Err(_) => super::PASS_SPAN_UNASKED,
        })
    }

    /// Where the boundaries start, once
    /// [`__crcbl_web_gpu_probe_pass_span_state`] answers
    /// [`super::PASS_SPAN_READY`]. Null while it has not; the pointer is stable
    /// until the next drain.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_pass_span_ptr() -> *const u8 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => probe.pass_span_bytes().as_ptr(),
            Err(_) => core::ptr::null(),
        })
    }

    /// How many bytes [`__crcbl_web_gpu_probe_pass_span_ptr`] points at — eight
    /// per query of [`super::PROBE_PASS_SPAN_QUERIES`] once the read is
    /// answered, and **zero when the replayer could not serve it**, which is the
    /// only way [`Reply::QueryResults`](crate::Reply) says so.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_pass_span_len() -> u32 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => u32::try_from(probe.pass_span_bytes().len()).unwrap_or(u32::MAX),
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
