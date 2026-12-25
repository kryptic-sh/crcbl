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
//! | [`__crcbl_web_gpu_probe_adapter_state`](shim::__crcbl_web_gpu_probe_adapter_state) | `() -> i32` | Drain whatever JS has committed and answer one of the `ADAPTER_*` codes. |
//! | [`__crcbl_web_gpu_probe_adapter_text_ptr`](shim::__crcbl_web_gpu_probe_adapter_text_ptr) | `() -> i32` | Where the adapter's name, or the reason there is none, starts. |
//! | [`__crcbl_web_gpu_probe_adapter_text_len`](shim::__crcbl_web_gpu_probe_adapter_text_len) | `() -> i32` | How long it is, in UTF-8 bytes. |
//! | [`__crcbl_web_gpu_probe_adapter_features_lo`](shim::__crcbl_web_gpu_probe_adapter_features_lo) | `() -> i32` | Low 32 bits of the granted adapter's [`Features`](crcbl_hal::Features). |
//! | [`__crcbl_web_gpu_probe_adapter_features_hi`](shim::__crcbl_web_gpu_probe_adapter_features_hi) | `() -> i32` | High 32 bits of the same. |
//! | [`__crcbl_web_gpu_probe_adapter_max_image_2d`](shim::__crcbl_web_gpu_probe_adapter_max_image_2d) | `() -> i32` | The granted adapter's [`Limits::max_image_2d`](crcbl_hal::Limits::max_image_2d). |
//! | [`__crcbl_web_gpu_probe_adapter_limit_count`](shim::__crcbl_web_gpu_probe_adapter_limit_count) | `() -> i32` | How many scalars a [`Limits`](crcbl_hal::Limits) flattens into, which is the length of the index order below. **The one count for the adapter's rows and the device's alike**, since the flattening belongs to the struct and not to the reply that carried it, and it answers the same before anything is granted or opened. |
//! | [`__crcbl_web_gpu_probe_adapter_limit_lo`](shim::__crcbl_web_gpu_probe_adapter_limit_lo) | `(i32) -> i32` | Low 32 bits of the granted adapter's limit scalar at `index`. `0` for an out-of-range index, and `0` is a legal value for every row. |
//! | [`__crcbl_web_gpu_probe_adapter_limit_hi`](shim::__crcbl_web_gpu_probe_adapter_limit_hi) | `(i32) -> i32` | High 32 bits of the same scalar. Zero on every row the seam declares `u32` or `f32`. |
//! | [`__crcbl_web_gpu_probe_device`](shim::__crcbl_web_gpu_probe_device) | `() -> i32` | Encode one device request for the adapter that was granted, and register its wait. `1`, or `0` if nothing has been granted yet, there was no room, or another channel is installed. |
//! | [`__crcbl_web_gpu_probe_device_state`](shim::__crcbl_web_gpu_probe_device_state) | `() -> i32` | Drain, and answer one of the `DEVICE_*` codes. |
//! | [`__crcbl_web_gpu_probe_device_reason_ptr`](shim::__crcbl_web_gpu_probe_device_reason_ptr) | `() -> i32` | Where the reason no device opened starts. Empty when one did. |
//! | [`__crcbl_web_gpu_probe_device_reason_len`](shim::__crcbl_web_gpu_probe_device_reason_len) | `() -> i32` | How long it is, in UTF-8 bytes. |
//! | [`__crcbl_web_gpu_probe_device_features_lo`](shim::__crcbl_web_gpu_probe_device_features_lo) | `() -> i32` | Low 32 bits of the **opened device's** [`Features`](crcbl_hal::Features). |
//! | [`__crcbl_web_gpu_probe_device_features_hi`](shim::__crcbl_web_gpu_probe_device_features_hi) | `() -> i32` | High 32 bits of the same. |
//! | [`__crcbl_web_gpu_probe_device_max_image_2d`](shim::__crcbl_web_gpu_probe_device_max_image_2d) | `() -> i32` | The opened device's [`Limits::max_image_2d`](crcbl_hal::Limits::max_image_2d). |
//! | [`__crcbl_web_gpu_probe_device_limit_lo`](shim::__crcbl_web_gpu_probe_device_limit_lo) | `(i32) -> i32` | Low 32 bits of the **opened device's** limit scalar at `index`, in the index order below and counted by [`__crcbl_web_gpu_probe_adapter_limit_count`](shim::__crcbl_web_gpu_probe_adapter_limit_count). `0` for an out-of-range index, and `0` is a legal value for every row. |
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
//! | [`__crcbl_web_gpu_probe_surface_caps_state`](shim::__crcbl_web_gpu_probe_surface_caps_state) | `() -> i32` | Drain, and answer one of the `SURFACE_CAPS_*` codes. |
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
//! | [`__crcbl_web_gpu_probe_dispatch`](shim::__crcbl_web_gpu_probe_dispatch) | `() -> i32` | Encode one frame — a compute pipeline that writes [`PROBE_DISPATCH_PATTERN`] into a storage buffer, a pass that binds and dispatches it, the copy to a host buffer, and a `request_readback` against [`PROBE_DISPATCH_READBACK`]. `1`, or `0` if no device has opened, the probe is re-entered, or another channel is installed. |
//! | [`__crcbl_web_gpu_probe_dispatch_poll`](shim::__crcbl_web_gpu_probe_dispatch_poll) | `() -> i32` | Poll the dispatch's readback once. `1` when a poll is on the stream, `0` when there is nothing to poll for. |
//! | [`__crcbl_web_gpu_probe_dispatch_state`](shim::__crcbl_web_gpu_probe_dispatch_state) | `() -> i32` | Drain, and answer one of the `DISPATCH_*` codes. |
//! | [`__crcbl_web_gpu_probe_dispatch_reason_ptr`](shim::__crcbl_web_gpu_probe_dispatch_reason_ptr) | `() -> i32` | Where the reason the dispatch readback stopped starts. Empty unless the state is [`DISPATCH_FAILED`] or [`DISPATCH_UNDECODABLE`]. |
//! | [`__crcbl_web_gpu_probe_dispatch_reason_len`](shim::__crcbl_web_gpu_probe_dispatch_reason_len) | `() -> i32` | How long it is, in UTF-8 bytes. |
//! | [`__crcbl_web_gpu_probe_dispatch_bytes_ptr`](shim::__crcbl_web_gpu_probe_dispatch_bytes_ptr) | `() -> i32` | Where the dispatched bytes start, once [`__crcbl_web_gpu_probe_dispatch_state`](shim::__crcbl_web_gpu_probe_dispatch_state) answers [`DISPATCH_READY`]. |
//! | [`__crcbl_web_gpu_probe_dispatch_bytes_len`](shim::__crcbl_web_gpu_probe_dispatch_bytes_len) | `() -> i32` | How many bytes there are, or `0` if the dispatch has not answered. |
//! | [`__crcbl_web_gpu_probe_dispatch_indirect`](shim::__crcbl_web_gpu_probe_dispatch_indirect) | `() -> i32` | Encode one frame — the dispatch probe's frame with the workgroup counts read out of a buffer: a `write_buffer` fills the args with a `1, 1, 1` decoy and the real [`PROBE_DISPATCH_INDIRECT_COUNTS`] at [`PROBE_DISPATCH_INDIRECT_ARGS_OFFSET`], and a compute pass dispatches off them. `1`, or `0` if no device has opened, the probe is re-entered, or another channel is installed. |
//! | [`__crcbl_web_gpu_probe_dispatch_indirect_poll`](shim::__crcbl_web_gpu_probe_dispatch_indirect_poll) | `() -> i32` | Poll the indirect dispatch's readback once. `1` when a poll is on the stream, `0` when there is nothing to poll for. |
//! | [`__crcbl_web_gpu_probe_dispatch_indirect_state`](shim::__crcbl_web_gpu_probe_dispatch_indirect_state) | `() -> i32` | Drain, and answer one of the `DISPATCH_INDIRECT_*` codes. |
//! | [`__crcbl_web_gpu_probe_dispatch_indirect_reason_ptr`](shim::__crcbl_web_gpu_probe_dispatch_indirect_reason_ptr) | `() -> i32` | Where the reason the indirect dispatch's readback stopped starts. Empty unless the state is [`DISPATCH_INDIRECT_FAILED`] or [`DISPATCH_INDIRECT_UNDECODABLE`]. |
//! | [`__crcbl_web_gpu_probe_dispatch_indirect_reason_len`](shim::__crcbl_web_gpu_probe_dispatch_indirect_reason_len) | `() -> i32` | How long it is, in UTF-8 bytes. |
//! | [`__crcbl_web_gpu_probe_dispatch_indirect_bytes_ptr`](shim::__crcbl_web_gpu_probe_dispatch_indirect_bytes_ptr) | `() -> i32` | Where the workgroup tally starts, once [`__crcbl_web_gpu_probe_dispatch_indirect_state`](shim::__crcbl_web_gpu_probe_dispatch_indirect_state) answers [`DISPATCH_INDIRECT_READY`]. |
//! | [`__crcbl_web_gpu_probe_dispatch_indirect_bytes_len`](shim::__crcbl_web_gpu_probe_dispatch_indirect_bytes_len) | `() -> i32` | How many bytes there are, or `0` if the indirect dispatch has not answered. |
//! | [`__crcbl_web_gpu_probe_copy_chain`](shim::__crcbl_web_gpu_probe_copy_chain) | `() -> i32` | Encode one frame — a dispatch that fills a storage buffer with [`PROBE_COPY_CHAIN_PATTERN`], a buffer→image copy into a texture, an image→image copy to a second texture, an image→buffer copy out to a host buffer, and a `request_readback` against [`PROBE_COPY_CHAIN_READBACK`]. `1`, or `0` if no device has opened, the probe is re-entered, or another channel is installed. |
//! | [`__crcbl_web_gpu_probe_copy_chain_poll`](shim::__crcbl_web_gpu_probe_copy_chain_poll) | `() -> i32` | Poll the copy chain's readback once. `1` when a poll is on the stream, `0` when there is nothing to poll for. |
//! | [`__crcbl_web_gpu_probe_copy_chain_state`](shim::__crcbl_web_gpu_probe_copy_chain_state) | `() -> i32` | Drain, and answer one of the `COPY_CHAIN_*` codes. |
//! | [`__crcbl_web_gpu_probe_copy_chain_reason_ptr`](shim::__crcbl_web_gpu_probe_copy_chain_reason_ptr) | `() -> i32` | Where the reason the copy chain readback stopped starts. Empty unless the state is [`COPY_CHAIN_FAILED`] or [`COPY_CHAIN_UNDECODABLE`]. |
//! | [`__crcbl_web_gpu_probe_copy_chain_reason_len`](shim::__crcbl_web_gpu_probe_copy_chain_reason_len) | `() -> i32` | How long it is, in UTF-8 bytes. |
//! | [`__crcbl_web_gpu_probe_copy_chain_bytes_ptr`](shim::__crcbl_web_gpu_probe_copy_chain_bytes_ptr) | `() -> i32` | Where the copied bytes start, once [`__crcbl_web_gpu_probe_copy_chain_state`](shim::__crcbl_web_gpu_probe_copy_chain_state) answers [`COPY_CHAIN_READY`]. |
//! | [`__crcbl_web_gpu_probe_copy_chain_bytes_len`](shim::__crcbl_web_gpu_probe_copy_chain_bytes_len) | `() -> i32` | How many bytes there are, or `0` if the copy chain has not answered. |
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
//! | [`__crcbl_web_gpu_probe_reconfigure`](shim::__crcbl_web_gpu_probe_reconfigure) | `(i32) -> i32` | Encode one frame — a surface on the canvas `canvas_id` names, a swapchain configured `Rgba8Unorm`, that swapchain reconfigured `Bgra8Unorm`, the acquired frame, a pass that clears it to [`PROBE_RECONFIGURE_COLOR`], the copy, submit, present, and a `request_readback` against [`PROBE_RECONFIGURE_READBACK`]. `1`, or `0` if no device has opened, the probe is re-entered, or another channel is installed. |
//! | [`__crcbl_web_gpu_probe_reconfigure_poll`](shim::__crcbl_web_gpu_probe_reconfigure_poll) | `() -> i32` | Poll the reconfigure probe's readback once. `1` when a poll is on the stream, `0` when there is nothing to poll for. |
//! | [`__crcbl_web_gpu_probe_reconfigure_state`](shim::__crcbl_web_gpu_probe_reconfigure_state) | `() -> i32` | Drain, and answer one of the `RECONFIGURE_*` codes. |
//! | [`__crcbl_web_gpu_probe_reconfigure_reason_ptr`](shim::__crcbl_web_gpu_probe_reconfigure_reason_ptr) | `() -> i32` | Where the reason the reconfigure readback stopped starts. Empty unless the state is [`RECONFIGURE_FAILED`] or [`RECONFIGURE_UNDECODABLE`]. |
//! | [`__crcbl_web_gpu_probe_reconfigure_reason_len`](shim::__crcbl_web_gpu_probe_reconfigure_reason_len) | `() -> i32` | How long it is, in UTF-8 bytes. |
//! | [`__crcbl_web_gpu_probe_reconfigure_bytes_ptr`](shim::__crcbl_web_gpu_probe_reconfigure_bytes_ptr) | `() -> i32` | Where the reconfigured bytes start, once [`__crcbl_web_gpu_probe_reconfigure_state`](shim::__crcbl_web_gpu_probe_reconfigure_state) answers [`RECONFIGURE_READY`]. |
//! | [`__crcbl_web_gpu_probe_reconfigure_bytes_len`](shim::__crcbl_web_gpu_probe_reconfigure_bytes_len) | `() -> i32` | How many bytes there are, or `0` if the reconfigure probe has not answered. |
//! | [`__crcbl_web_gpu_probe_indirect_draw`](shim::__crcbl_web_gpu_probe_indirect_draw) | `() -> i32` | Encode one frame — the draw probe's pipeline, a `write_buffer` filling an indirect-args buffer with [`PROBE_INDIRECT_DRAW_ARGS_BYTES`] and an index buffer with [`PROBE_INDIRECT_DRAW_INDEX_BYTES`], a pass that clears to [`PROBE_INDIRECT_DRAW_CLEAR`] then binds the pipeline and index buffer and records a `drawIndexedIndirect`, the copy, and a `request_readback` against [`PROBE_INDIRECT_DRAW_READBACK`]. `1`, or `0` if no device has opened, the probe is re-entered, or another channel is installed. |
//! | [`__crcbl_web_gpu_probe_indirect_draw_poll`](shim::__crcbl_web_gpu_probe_indirect_draw_poll) | `() -> i32` | Poll the indirect draw's readback once. `1` when a poll is on the stream, `0` when there is nothing to poll for. |
//! | [`__crcbl_web_gpu_probe_indirect_draw_state`](shim::__crcbl_web_gpu_probe_indirect_draw_state) | `() -> i32` | Drain, and answer one of the `INDIRECT_DRAW_*` codes. |
//! | [`__crcbl_web_gpu_probe_indirect_draw_reason_ptr`](shim::__crcbl_web_gpu_probe_indirect_draw_reason_ptr) | `() -> i32` | Where the reason the indirect draw readback stopped starts. Empty unless the state is [`INDIRECT_DRAW_FAILED`] or [`INDIRECT_DRAW_UNDECODABLE`]. |
//! | [`__crcbl_web_gpu_probe_indirect_draw_reason_len`](shim::__crcbl_web_gpu_probe_indirect_draw_reason_len) | `() -> i32` | How long it is, in UTF-8 bytes. |
//! | [`__crcbl_web_gpu_probe_indirect_draw_bytes_ptr`](shim::__crcbl_web_gpu_probe_indirect_draw_bytes_ptr) | `() -> i32` | Where the drawn pixels start, once [`__crcbl_web_gpu_probe_indirect_draw_state`](shim::__crcbl_web_gpu_probe_indirect_draw_state) answers [`INDIRECT_DRAW_READY`]. |
//! | [`__crcbl_web_gpu_probe_indirect_draw_bytes_len`](shim::__crcbl_web_gpu_probe_indirect_draw_bytes_len) | `() -> i32` | How many bytes there are, or `0` if the indirect draw has not answered. |
//! | [`__crcbl_web_gpu_probe_depth`](shim::__crcbl_web_gpu_probe_depth) | `() -> i32` | Encode one frame — a [`Format::D32Float`](crcbl_hal::Format::D32Float) atlas and a view of it, a pass whose only attachment is that view cleared to [`PROBE_DEPTH_CLEAR`] and stored, an image→buffer copy of its [`ImageAspect::DEPTH`](crcbl_hal::ImageAspect::DEPTH) plane, and a `request_readback` against [`PROBE_DEPTH_READBACK`]. `1`, or `0` if no device has opened, the probe is re-entered, or another channel is installed. |
//! | [`__crcbl_web_gpu_probe_depth_poll`](shim::__crcbl_web_gpu_probe_depth_poll) | `() -> i32` | Poll the depth readback once. `1` when a poll is on the stream, `0` when there is nothing to poll for. |
//! | [`__crcbl_web_gpu_probe_depth_state`](shim::__crcbl_web_gpu_probe_depth_state) | `() -> i32` | Drain, and answer one of the `DEPTH_*` codes. |
//! | [`__crcbl_web_gpu_probe_depth_reason_ptr`](shim::__crcbl_web_gpu_probe_depth_reason_ptr) | `() -> i32` | Where the reason the depth readback stopped starts. Empty unless the state is [`DEPTH_FAILED`] or [`DEPTH_UNDECODABLE`]. |
//! | [`__crcbl_web_gpu_probe_depth_reason_len`](shim::__crcbl_web_gpu_probe_depth_reason_len) | `() -> i32` | How long it is, in UTF-8 bytes. |
//! | [`__crcbl_web_gpu_probe_depth_bytes_ptr`](shim::__crcbl_web_gpu_probe_depth_bytes_ptr) | `() -> i32` | Where the depth plane starts, once [`__crcbl_web_gpu_probe_depth_state`](shim::__crcbl_web_gpu_probe_depth_state) answers [`DEPTH_READY`]. |
//! | [`__crcbl_web_gpu_probe_depth_bytes_len`](shim::__crcbl_web_gpu_probe_depth_bytes_len) | `() -> i32` | How many bytes there are, or `0` if the depth probe has not answered. |
//! | [`__crcbl_web_gpu_probe_stencil`](shim::__crcbl_web_gpu_probe_stencil) | `() -> i32` | Encode one frame — an `Rgba8Unorm` target and a [`Format::D24UnormS8Uint`](crcbl_hal::Format::D24UnormS8Uint) one, a pipeline comparing the stencil plane [`CompareOp::Equal`](crcbl_hal::CompareOp::Equal) against whatever the pass last set, a pass that clears the plane to [`PROBE_STENCIL_CLEARED`] and draws twice with `set_stencil_reference` before each, the copy, and a `request_readback` against [`PROBE_STENCIL_READBACK`]. `1`, or `0` if no device has opened, the probe is re-entered, or another channel is installed. |
//! | [`__crcbl_web_gpu_probe_stencil_poll`](shim::__crcbl_web_gpu_probe_stencil_poll) | `() -> i32` | Poll the stencil readback once. `1` when a poll is on the stream, `0` when there is nothing to poll for. |
//! | [`__crcbl_web_gpu_probe_stencil_state`](shim::__crcbl_web_gpu_probe_stencil_state) | `() -> i32` | Drain, and answer one of the `STENCIL_*` codes. |
//! | [`__crcbl_web_gpu_probe_stencil_reason_ptr`](shim::__crcbl_web_gpu_probe_stencil_reason_ptr) | `() -> i32` | Where the reason the stencil readback stopped starts. Empty unless the state is [`STENCIL_FAILED`] or [`STENCIL_UNDECODABLE`]. |
//! | [`__crcbl_web_gpu_probe_stencil_reason_len`](shim::__crcbl_web_gpu_probe_stencil_reason_len) | `() -> i32` | How long it is, in UTF-8 bytes. |
//! | [`__crcbl_web_gpu_probe_stencil_bytes_ptr`](shim::__crcbl_web_gpu_probe_stencil_bytes_ptr) | `() -> i32` | Where the drawn pixels start, once [`__crcbl_web_gpu_probe_stencil_state`](shim::__crcbl_web_gpu_probe_stencil_state) answers [`STENCIL_READY`]. |
//! | [`__crcbl_web_gpu_probe_stencil_bytes_len`](shim::__crcbl_web_gpu_probe_stencil_bytes_len) | `() -> i32` | How many bytes there are, or `0` if the stencil probe has not answered. |
//! | [`__crcbl_web_gpu_probe_msaa_samples`](shim::__crcbl_web_gpu_probe_msaa_samples) | `() -> i32` | The opened device's [`Limits::max_sample_count`](crcbl_hal::Limits::max_sample_count) — what [`__crcbl_web_gpu_probe_msaa`](shim::__crcbl_web_gpu_probe_msaa) decides on. `0` if no device has opened. |
//! | [`__crcbl_web_gpu_probe_msaa`](shim::__crcbl_web_gpu_probe_msaa) | `() -> i32` | Encode one frame — a [`PROBE_MSAA_SAMPLES`]-sample colour target and a single-sampled one, a buffer→image prime filling the second with [`PROBE_MSAA_POISON_BYTES`], a pass with **no draws** that clears the first to [`PROBE_MSAA_CLEAR_BYTES`] and names the second in [`ColorAttachment::resolve`](crcbl_hal::ColorAttachment::resolve), the copy, and a `request_readback` against [`PROBE_MSAA_READBACK`]. `1`, or `0` if no device has opened, the device reports fewer than [`PROBE_MSAA_SAMPLES`] samples, the probe is re-entered, or another channel is installed. |
//! | [`__crcbl_web_gpu_probe_msaa_poll`](shim::__crcbl_web_gpu_probe_msaa_poll) | `() -> i32` | Poll the resolve's readback once. `1` when a poll is on the stream, `0` when there is nothing to poll for. |
//! | [`__crcbl_web_gpu_probe_msaa_state`](shim::__crcbl_web_gpu_probe_msaa_state) | `() -> i32` | Drain, and answer one of the `MSAA_*` codes. |
//! | [`__crcbl_web_gpu_probe_msaa_reason_ptr`](shim::__crcbl_web_gpu_probe_msaa_reason_ptr) | `() -> i32` | Where the reason the MSAA readback stopped starts. Empty unless the state is [`MSAA_FAILED`] or [`MSAA_UNDECODABLE`]. |
//! | [`__crcbl_web_gpu_probe_msaa_reason_len`](shim::__crcbl_web_gpu_probe_msaa_reason_len) | `() -> i32` | How long it is, in UTF-8 bytes. |
//! | [`__crcbl_web_gpu_probe_msaa_bytes_ptr`](shim::__crcbl_web_gpu_probe_msaa_bytes_ptr) | `() -> i32` | Where the resolved texels start, once [`__crcbl_web_gpu_probe_msaa_state`](shim::__crcbl_web_gpu_probe_msaa_state) answers [`MSAA_READY`]. |
//! | [`__crcbl_web_gpu_probe_msaa_bytes_len`](shim::__crcbl_web_gpu_probe_msaa_bytes_len) | `() -> i32` | How many bytes there are, or `0` if the MSAA probe has not answered. |
//! | [`__crcbl_web_gpu_probe_occlusion`](shim::__crcbl_web_gpu_probe_occlusion) | `() -> i32` | Encode one frame — a [`PROBE_OCCLUSION_QUERIES`]-query [`QueryKind::Occlusion`](crcbl_hal::QueryKind::Occlusion) set, a `QUERY_RESOLVE` destination filled with [`PROBE_OCCLUSION_SENTINEL`], the reset and the resolve over it, the copy, a `request_readback` against [`PROBE_OCCLUSION_READBACK`], and a `query_results` ask reading the same queries the other way. `1`, or `0` if no device has opened, the probe is re-entered, or another channel is installed. |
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
//! | [`__crcbl_web_gpu_probe_parity`](shim::__crcbl_web_gpu_probe_parity) | `() -> i32` | Build a [`WebGpuDevice`](crate::hal::WebGpuDevice) around the opened device's caps, walk its whole [`supports`](crcbl_hal::Device::supports) matrix and hold it against [`DIVERGENCES`](crcbl_hal::DIVERGENCES). One of the `PARITY_*` codes. Asks the browser nothing. |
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
//! put another number in one — [`PROBE_INDIRECT_DRAW_ARGS_BYTES`] zeroes the field in
//! every structure it holds, because on a device without the gate it must. What
//! the device buys is the *difference* group AI reads back: the same quad,
//! drawn twice off structures that differ only in that field, lands on opposite
//! halves of its target, and no device that withheld the gate can show that.
//!
//! [`TEXTURE_COMPRESSION_BC`](crcbl_hal::Features::TEXTURE_COMPRESSION_BC) is
//! the last, on the same test once more: this crate reports it off the browser's
//! `texture-compression-bc`, [`Format`](crcbl_hal::Format) spells nine BC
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
//! [`BufferDesc`](crcbl_hal::BufferDesc) comes from the device, but the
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
//! [`SamplerDesc::default`](crcbl_hal::SamplerDesc::default) carries — which crosses the wire verbatim by the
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
//! [`Format`](crcbl_hal::Format) for — and which nothing here can provoke on
//! demand. So what a browser gate can observe of this command is the *answer*,
//! and [`SURFACE_CAPS_REFUSED`] is a path `cargo test` drives rather than a browser.
//!
//! `web/engine/gpu-probe.js` is the page's half, and
//! `web/tools/browser-e2e.mjs` is what drives it in a real browser.

use std::cell::RefCell;
use std::rc::Rc;

use crcbl_core::Handle;

use self::occlusion::OcclusionValuesProbe;
use self::parity::ParityReport;
use self::pass_span::PassSpanProbe;
use self::timestamp::TimestampProbe;
use crate::device::DeviceRequest;
use crate::instance::{AdapterRequest, SurfaceCapsRequest};
use crate::reply::Reply;
use crate::web::{StreamChannel, install};

mod adapter;
mod bc_sample;
mod clamp;
mod copy_chain;
mod depth;
mod device;
mod dispatch;
mod dispatch_indirect;
mod draw;
mod fill;
mod first_instance;
mod indirect_draw;
mod limits;
mod msaa;
mod occlusion;
mod parity;
mod pass_span;
mod pipelines;
mod present;
mod readback;
mod reconfigure;
mod resources;
mod stencil;
mod surface_caps;
mod texture_sample;
mod timestamp;

pub use adapter::*;
pub use bc_sample::*;
pub use clamp::*;
pub use copy_chain::*;
pub use depth::*;
pub use device::*;
pub use dispatch::*;
pub use dispatch_indirect::*;
pub use draw::*;
pub use fill::*;
pub use first_instance::*;
pub use indirect_draw::*;
pub use msaa::*;
pub use occlusion::*;
pub use parity::*;
pub use pass_span::*;
pub use pipelines::*;
pub use present::*;
pub use readback::*;
pub use reconfigure::*;
pub use resources::*;
pub use stencil::*;
pub use surface_caps::*;
pub use texture_sample::*;
pub use timestamp::*;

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
// **Named `PROBE_DISPATCH_INDIRECT_*`.** `PROBE_INDIRECT_DRAW_*` is the indirect
// *draw* probe (group Z), which is the graphics half of the same idea; this is
// the compute half and takes the prefix that says so.

/// State of a readback-shaped probe, from the setup frame through the poll
/// protocol to the bytes or the reason it stopped.
///
/// Shared by every probe whose setup frame ends in `request_readback` and is
/// answered by [`Reply::ReadbackReady`], [`Reply::ReadbackPending`], or
/// [`Reply::ReadbackFailed`]. Unlike [`SurfaceCapsRequest`], whose one query has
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
    /// is left alone, exactly as [`SurfaceCapsRequest::absorb`] leaves the other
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
    state: AdapterRequest,
    /// The adapter's name, the reason there is none, or a decode error.
    text: String,
    device: DeviceRequest,
    /// Why no device opened, or a decode error. Its own string rather than a
    /// share of [`text`](Self::text): the probes settle at different times and
    /// each export reads the text belonging to its own `state` call, so one
    /// buffer would mean whichever ran last.
    reason: String,
    caps: SurfaceCapsRequest,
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
            state: AdapterRequest::Unasked,
            text: String::new(),
            device: DeviceRequest::Unasked,
            reason: String::new(),
            caps: SurfaceCapsRequest::Unasked,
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
}

/// The JS→wasm ABI. See the [module docs](self) for the whole contract.
///
/// `#[unsafe(no_mangle)]` only on `wasm32`. None of these is `unsafe`: none
/// dereferences a pointer the caller supplied.
pub mod shim {
    pub use super::adapter::shim::*;
    pub use super::bc_sample::shim::*;
    pub use super::clamp::shim::*;
    pub use super::copy_chain::shim::*;
    pub use super::depth::shim::*;
    pub use super::device::shim::*;
    pub use super::dispatch::shim::*;
    pub use super::dispatch_indirect::shim::*;
    pub use super::draw::shim::*;
    pub use super::fill::shim::*;
    pub use super::first_instance::shim::*;
    pub use super::indirect_draw::shim::*;
    pub use super::msaa::shim::*;
    pub use super::occlusion::shim::*;
    pub use super::parity::shim::*;
    pub use super::pass_span::shim::*;
    pub use super::pipelines::shim::*;
    pub use super::present::shim::*;
    pub use super::readback::shim::*;
    pub use super::reconfigure::shim::*;
    pub use super::resources::shim::*;
    pub use super::stencil::shim::*;
    pub use super::surface_caps::shim::*;
    pub use super::texture_sample::shim::*;
    pub use super::timestamp::shim::*;
}

#[cfg(test)]
mod tests;
