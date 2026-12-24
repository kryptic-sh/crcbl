//! Surface-present readback probe: state codes, fixtures, [`Probe`] methods, and wasm exports.

use crcbl_hal::{
    BufferDesc, BufferHandle, BufferImageCopy, BufferUsage, ClearValue, ColorAttachment,
    CommandBufferHandle, CommandEncoderDesc, CompositeAlpha, Extent3d, Format, ImageAspect,
    ImageHandle, ImageSubresourceLayers, ImageViewHandle, LoadOp, MemoryLocation, Offset3d,
    PresentInfo, PresentMode, QueueHandle, ReadbackDesc, ReadbackHandle, Rect2d, RenderPassDesc,
    StoreOp, SubmitInfo, SurfaceHandle, SwapchainDesc, SwapchainHandle,
};

use super::{PROBE_READBACK_SIZE, Probe, ReadbackState, probe_handle};

/// Nothing has been asked, or there is no channel to ask through.
pub const PRESENT_UNASKED: u32 = 0;
/// The setup frame — a surface, a configured swapchain, the acquired frame, the
/// host buffer, an encoder, a render pass that clears the acquired view to
/// [`PROBE_PRESENT_COLOR`],
/// the copy, the submit, the present, and the request — is on the stream, and no
/// poll has been issued.
pub const PRESENT_REQUESTED: u32 = 1;
/// A [`poll_readback`](crate::StreamWriter::poll_readback) is out and its reply
/// has not arrived.
pub const PRESENT_WAITING: u32 = 2;
/// The last poll was answered [`Pending`](crcbl_hal::ReadbackState::Pending):
/// the map has not resolved yet, so the next frame polls again.
pub const PRESENT_PENDING: u32 = 3;
/// The bytes are in. [`shim::__crcbl_web_gpu_probe_present_bytes_ptr`] and
/// [`shim::__crcbl_web_gpu_probe_present_bytes_len`] carry them — 64×64
/// texels, every one [`PROBE_PRESENT_COLOR_BYTES`] to within
/// [`PROBE_PRESENT_COLOR_TOLERANCE`] if the real canvas context path acquired,
/// rendered, sRGB-encoded and copied a frame end to end.
pub const PRESENT_READY: u32 = 4;
/// The committed reply buffer would not decode, or answered a command nobody
/// asked; the reason is the [`DecodeError`](crate::DecodeError).
/// [`COMPUTE_UNDECODABLE`](crate::probe::COMPUTE_UNDECODABLE)'s twin.
pub const PRESENT_UNDECODABLE: u32 = 5;
/// The browser refused the present readback and said why: a
/// [`Reply::ReadbackFailed`](crate::reply::Reply::ReadbackFailed) named this probe's poll. The reason is the
/// browser's own words, carried by
/// [`shim::__crcbl_web_gpu_probe_present_reason_ptr`] and
/// [`shim::__crcbl_web_gpu_probe_present_reason_len`].
///
/// **A settled code, not a step.** A readback is answered exactly once, so
/// nothing further is coming and the probe stops here instead of polling on
/// to the gate's deadline — which is what used to turn a named refusal into
/// a timeout.
pub const PRESENT_FAILED: u32 = 6;
/// The colour the present probe clears the acquired frame to —
/// `vec4<f32>(0.25, 0.75, 0.125, 1.0)`.
///
/// **EVERY COMPONENT IS A MID-TONE, AND THAT IS THE WHOLE POINT.** `0.0` and
/// `1.0` are fixed points of the sRGB transfer function, so a probe that cleared
/// to red would read the same bytes back out of a linear target and an sRGB one
/// and could not tell them apart — which is exactly how a browser build that
/// presented every frame a transfer function too dark passed this gate. These
/// three land 73, 34 and 67 byte levels away from their unencoded selves.
pub const PROBE_PRESENT_COLOR: [f32; 4] = [0.25, 0.75, 0.125, 1.0];
/// [`PROBE_PRESENT_COLOR`] as the bytes an **sRGB-encoded** texel holds — what
/// the gate checks every pixel against, and the observable that says the canvas
/// frame was encoded.
///
/// The sRGB transfer function `1.055 * u.powf(1.0 / 2.4) - 0.055` applied to
/// each of the three colour components and scaled to 8 bits: `0.25 → 136.96`,
/// `0.75 → 224.61`, `0.125 → 99.09`, with alpha never encoded. **A linear target
/// reads back `[64, 191, 32, 255]` instead** — that is the bug these numbers
/// exist to catch, and the two sets share no component.
///
/// Rounding is the implementation's, so the gate compares within
/// [`PROBE_PRESENT_COLOR_TOLERANCE`] rather than exactly; the nearest pair of
/// values it must still separate is 34 levels apart.
pub const PROBE_PRESENT_COLOR_BYTES: [u8; 4] = [137, 225, 99, 255];
/// How far off [`PROBE_PRESENT_COLOR_BYTES`] a texel may be.
///
/// Every other probe in this file compares bytes exactly, and can: their colours
/// are exact in 8 bits and pass through no transfer function. This one asks the
/// hardware to *evaluate* one, and the specification fixes neither the precision
/// of that evaluation nor the rounding of the result — `0.75` encodes to
/// `224.61`, which is a tenth of a level from the boundary between two bytes. A
/// window of two levels covers that on any implementation and is still 17 times
/// narrower than the gap to the unencoded value.
pub const PROBE_PRESENT_COLOR_TOLERANCE: u8 = 2;
/// [`PROBE_PRESENT_COLOR`] as the bytes a **linear** target would hold, which is
/// what a canvas presented without the sRGB view reads back.
///
/// Not something the probe expects — it is what the probe must **not** see, and
/// it is written down so the gate's failure detail can name what went wrong
/// rather than only that the numbers were unequal. Each component is
/// `round(u * 255)`.
pub const PROBE_PRESENT_UNENCODED_BYTES: [u8; 4] = [64, 191, 32, 255];
/// The surface the present probe creates on the page's canvas. `5 << 32`.
pub const PROBE_PRESENT_SURFACE: SurfaceHandle = probe_handle(5 << 32);
/// The swapchain the present probe configures on its surface. `5 << 32`.
pub const PROBE_PRESENT_SWAPCHAIN: SwapchainHandle = probe_handle(5 << 32);
/// The descriptor the present probe configures its swapchain with — a 64×64
/// [`Format::Rgba8UnormSrgb`] surface, `Fifo` and `Opaque` (the two a browser
/// canvas offers), on [`PROBE_PRESENT_SURFACE`].
///
/// **sRGB, AND A CANVAS CANNOT BE CONFIGURED WITH IT.**
/// `GPUCanvasConfiguration.format` takes only `rgba8unorm` and `bgra8unorm` and
/// refuses an `-srgb` one, so this is the format the *engine* asks for and not
/// the one the canvas is configured with: `web/engine/gpu-replay.js` configures
/// the base and names this in `viewFormats`, then views the acquired frame
/// through it. Asking for it here is what makes that path load-bearing —
/// [`SurfaceCaps::preferred_format`](crcbl_hal::SurfaceCaps::preferred_format)
/// hands the engine exactly this on a real canvas, because every pass above the
/// seam writes display-referred values and leaves the encode to the hardware.
#[must_use]
pub const fn probe_present_swapchain_desc() -> SwapchainDesc<'static> {
    SwapchainDesc {
        label: Some("crcbl-webgpu present swapchain"),
        surface: PROBE_PRESENT_SURFACE,
        format: Format::Rgba8UnormSrgb,
        extent: (PROBE_READBACK_SIZE, PROBE_READBACK_SIZE),
        image_count: 2,
        present_mode: PresentMode::Fifo,
        composite_alpha: CompositeAlpha::Opaque,
    }
}
/// The image handle the acquired frame is filed under. `5 << 32`.
pub const PROBE_PRESENT_IMAGE: ImageHandle = probe_handle(5 << 32);
/// The image-view handle the acquired frame's view is filed under, and the pass
/// clears. `5 << 32`.
pub const PROBE_PRESENT_VIEW: ImageViewHandle = probe_handle(5 << 32);
/// The buffer handle the presented pixels are copied into and read back from.
/// `5 << 32`.
pub const PROBE_PRESENT_BUFFER: BufferHandle = probe_handle(5 << 32);
/// The buffer the presented pixels are copied into and read back from — the
/// readback buffer's shape (`64 * 64 * 4` bytes, [`MemoryLocation::HostReadback`],
/// [`BufferUsage::TRANSFER_DST`]) under [`PROBE_PRESENT_BUFFER`].
#[must_use]
pub const fn probe_present_buffer_desc() -> BufferDesc<'static> {
    BufferDesc {
        label: Some("crcbl-webgpu present buffer"),
        size: (PROBE_READBACK_SIZE as u64) * (PROBE_READBACK_SIZE as u64) * 4,
        usage: BufferUsage::TRANSFER_DST,
        memory: MemoryLocation::HostReadback,
    }
}
/// The queue the present probe names in its command encoder. `5 << 32`.
pub const PROBE_PRESENT_QUEUE: QueueHandle = probe_handle(5 << 32);
/// The command buffer the present probe finishes its encoder into. `5 << 32`.
pub const PROBE_PRESENT_COMMAND_BUFFER: CommandBufferHandle = probe_handle(5 << 32);
/// The in-flight readback the present probe requests and polls. `5 << 32`.
pub const PROBE_PRESENT_READBACK: ReadbackHandle = probe_handle(5 << 32);
/// The image→buffer copy that moves the acquired-and-cleared pixels into the
/// readback buffer — tightly packed (`64 × 4 = 256` bytes per row), the whole
/// 64×64 mip-0 slice, under the present probe's own image and buffer handles.
///
/// **Recorded before the present**, which is legal because the present is a
/// no-op here: the copy reads the acquired texture the configured canvas handed
/// back, and the `COPY_SRC` usage
/// [`create_swapchain`](crate::StreamWriter::create_swapchain) configures the
/// context with is what lets that copy exist. See
/// [`shim::__crcbl_web_gpu_probe_present`].
#[must_use]
pub const fn probe_present_copy() -> BufferImageCopy {
    BufferImageCopy {
        buffer: PROBE_PRESENT_BUFFER,
        buffer_offset: 0,
        buffer_row_length: 0,
        buffer_image_height: 0,
        image: PROBE_PRESENT_IMAGE,
        image_subresource: ImageSubresourceLayers {
            aspect: ImageAspect::COLOR,
            mip: 0,
            base_layer: 0,
            layer_count: 1,
        },
        image_offset: Offset3d { x: 0, y: 0, z: 0 },
        image_extent: Extent3d::d2(PROBE_READBACK_SIZE, PROBE_READBACK_SIZE),
    }
}

impl Probe {
    /// Encode the present setup frame: a surface on the page's canvas, a
    /// swapchain configured on it, the acquired frame, a pass that clears the
    /// acquired view to [`PROBE_PRESENT_COLOR`], the copy to a host buffer, a
    /// submit, a no-op present, and the request that is read back.
    ///
    /// **One frame, many commands, no reply** — [`request_draw`](Self::request_draw)'s
    /// shape on the present path, and the first probe to drive a *real canvas
    /// context*. It records the surface (naming the canvas `canvas_id` is the
    /// page's key for), the swapchain (a `configure`), the acquire (a
    /// `getCurrentTexture` that binds [`PROBE_PRESENT_IMAGE`] and its view), the
    /// host buffer, an encoder, a render pass that clears
    /// [`PROBE_PRESENT_VIEW`] to [`PROBE_PRESENT_COLOR`], the copy out of the
    /// acquired image, the
    /// finish, the submit, the present (a no-op) and the `request_readback` under
    /// [`PROBE_PRESENT_READBACK`]. None is answered — every handle is
    /// caller-allocated — so it is [`encode`](StreamChannel::encode); the poll is
    /// what is awaited.
    ///
    /// **The copy is recorded before the present, which is deliberate**: the
    /// present is a no-op, so it changes nothing, and reading the acquired texture
    /// first is what makes the presented frame observable. That copy can exist at
    /// all only because [`create_swapchain`](crate::StreamWriter::create_swapchain)
    /// configures the canvas context with `COPY_SRC` beside the render-target
    /// usage — see `web/engine/gpu-replay.js`.
    ///
    /// `false` until a device has opened, [`request_draw`](Self::request_draw)'s
    /// ordering rule — every command after the surface is a device method.
    pub(super) fn request_present(&mut self, canvas_id: u32) -> bool {
        if self.opened().is_none() {
            return false;
        }
        let Some(channel) = self.channel() else {
            return false;
        };
        let encoded = channel
            .encode(|stream| {
                stream.create_surface(PROBE_PRESENT_SURFACE, canvas_id);
                stream.create_swapchain(PROBE_PRESENT_SWAPCHAIN, &probe_present_swapchain_desc());
                stream.acquire_next_frame(
                    PROBE_PRESENT_SWAPCHAIN,
                    PROBE_PRESENT_IMAGE,
                    PROBE_PRESENT_VIEW,
                );
                stream.create_buffer(PROBE_PRESENT_BUFFER, &probe_present_buffer_desc());
                stream.create_command_encoder(&CommandEncoderDesc {
                    label: Some("crcbl-webgpu present encoder"),
                    queue: PROBE_PRESENT_QUEUE,
                });
                let attachments = [ColorAttachment {
                    view: PROBE_PRESENT_VIEW,
                    resolve: None,
                    load: LoadOp::Clear,
                    store: StoreOp::Store,
                    clear: ClearValue::color(PROBE_PRESENT_COLOR),
                }];
                stream.begin_render_pass(&RenderPassDesc {
                    label: Some("crcbl-webgpu present clear"),
                    color_attachments: &attachments,
                    depth_stencil_attachment: None,
                    render_area: Rect2d::from_size(PROBE_READBACK_SIZE, PROBE_READBACK_SIZE),
                    timestamp_writes: None,
                    statistics_writes: None,
                });
                stream.end_render_pass();
                stream.copy_image_to_buffer(&probe_present_copy());
                stream.finish(PROBE_PRESENT_COMMAND_BUFFER);
                stream.submit(&SubmitInfo::new(&[PROBE_PRESENT_COMMAND_BUFFER]));
                stream.present(&PresentInfo {
                    swapchain: PROBE_PRESENT_SWAPCHAIN,
                    waits: &[],
                    present_id: None,
                });
                stream.request_readback(
                    PROBE_PRESENT_READBACK,
                    &ReadbackDesc {
                        label: Some("crcbl-webgpu present readback"),
                        buffer: PROBE_PRESENT_BUFFER,
                        offset: 0,
                        size: probe_present_buffer_desc().size,
                        after: None,
                    },
                )
            })
            .is_some();
        if encoded {
            self.present = ReadbackState::Requested;
        }
        encoded
    }
    /// Encode one [`poll_readback`](crate::StreamWriter::poll_readback) for the
    /// present's readback and register its wait, unless it is already waiting or
    /// ready — [`poll_readback`](Self::poll_readback)'s protocol on the present's
    /// handle.
    pub(super) fn poll_present(&mut self) -> bool {
        if !self.present.can_poll() {
            return false;
        }
        let Some(channel) = self.channel() else {
            return false;
        };
        let Some(sequence) =
            channel.encode_awaited(|stream| stream.poll_readback(PROBE_PRESENT_READBACK))
        else {
            return false;
        };
        self.present = ReadbackState::Waiting { sequence };
        true
    }
    /// Drain, absorb, and report where the present readback has got to.
    pub(super) fn present_state(&mut self) -> u32 {
        if let Some(error) = self.drain() {
            self.present = ReadbackState::Undecodable {
                reason: error.to_string(),
            };
            return PRESENT_UNDECODABLE;
        }
        match &self.present {
            ReadbackState::Unasked => PRESENT_UNASKED,
            ReadbackState::Requested => PRESENT_REQUESTED,
            ReadbackState::Waiting { .. } => PRESENT_WAITING,
            ReadbackState::Pending => PRESENT_PENDING,
            ReadbackState::Ready { .. } => PRESENT_READY,
            ReadbackState::Failed { .. } => PRESENT_FAILED,
            ReadbackState::Undecodable { .. } => PRESENT_UNDECODABLE,
        }
    }
    /// The bytes the present readback came back with, or an empty slice if it has
    /// not.
    pub(super) fn present_bytes(&self) -> &[u8] {
        self.present.bytes()
    }
}

pub(super) mod shim {
    use super::super::PROBE;
    use super::PRESENT_UNASKED;

    /// Ask the page to present a frame to the canvas `canvas_id` names and start
    /// reading it back on the device it opened.
    ///
    /// `1` when the setup frame — the surface, the configured swapchain, the
    /// acquired frame, the host buffer, an encoder, a pass that clears the acquired
    /// view, the copy, finish, submit, present and `request_readback` — is on the
    /// stream; `0` when no device has opened yet, the probe is re-entered, or
    /// another channel is installed.
    ///
    /// **This is the decisive observation point of the present arm, and the first
    /// proof the real canvas-context path works end to end**: a stub that skips the
    /// configure/acquire/render leaves a black/zero canvas, so reading back
    /// [`PROBE_PRESENT_COLOR_BYTES`](super::PROBE_PRESENT_COLOR_BYTES) can only come
    /// from a `configure` + `getCurrentTexture` + render + copy that actually ran.
    ///
    /// **And the swapchain it asks for is sRGB**, so those bytes are also the only
    /// proof anywhere that a canvas frame is *encoded*. A canvas cannot be
    /// configured `-srgb`, so the page has to configure the base format and reach
    /// the encode through `viewFormats`; skip either half and the readback is
    /// [`PROBE_PRESENT_UNENCODED_BYTES`](super::PROBE_PRESENT_UNENCODED_BYTES) —
    /// the whole frame a transfer function too dark, which is what shipped.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_present(canvas_id: u32) -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => u32::from(probe.request_present(canvas_id)),
            Err(_) => 0,
        })
    }
    /// Poll the present probe's in-flight readback, once, on the reply channel.
    ///
    /// `1` when a [`poll_readback`](crate::StreamWriter::poll_readback) is on the
    /// stream with its wait registered; `0` when there is nothing to poll for. A
    /// no-op until the previous poll is answered, so the gate can call it blindly.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_present_poll() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => u32::from(probe.poll_present()),
            Err(_) => 0,
        })
    }
    /// Drain the replies and report where the present probe's readback has got to
    /// — one of the `PRESENT_*` codes.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_present_state() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => probe.present_state(),
            Err(_) => super::PRESENT_UNASKED,
        })
    }
    /// Where the reason belonging to the last
    /// [`__crcbl_web_gpu_probe_present_state`] starts — the browser's words under
    /// [`PRESENT_FAILED`](super::PRESENT_FAILED), the decode error under
    /// [`PRESENT_UNDECODABLE`](super::PRESENT_UNDECODABLE), and empty otherwise.
    /// Allocates nothing.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_present_reason_ptr() -> *const u8 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => probe.present.reason().as_ptr(),
            Err(_) => core::ptr::null(),
        })
    }
    /// How long that reason is, in UTF-8 bytes. Allocates nothing.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_present_reason_len() -> u32 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => u32::try_from(probe.present.reason().len()).unwrap_or(u32::MAX),
            Err(_) => 0,
        })
    }
    /// A pointer into wasm memory to the bytes the present probe's readback came
    /// back with.
    ///
    /// Read [`__crcbl_web_gpu_probe_present_bytes_len`] bytes from here, and only
    /// once [`__crcbl_web_gpu_probe_present_state`] has answered
    /// [`PRESENT_READY`](super::PRESENT_READY). Nothing here grows wasm memory, so
    /// the pointer is stable until the next drain.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_present_bytes_ptr() -> *const u8 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => probe.present_bytes().as_ptr(),
            Err(_) => core::ptr::null(),
        })
    }
    /// How many bytes [`__crcbl_web_gpu_probe_present_bytes_ptr`] points at — the
    /// present probe's readback length, or `0` if it has not answered.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_present_bytes_len() -> u32 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => u32::try_from(probe.present_bytes().len()).unwrap_or(u32::MAX),
            Err(_) => 0,
        })
    }
}

#[cfg(test)]
mod tests;
