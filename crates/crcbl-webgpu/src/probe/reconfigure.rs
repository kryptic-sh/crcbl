//! Swapchain-reconfigure readback probe: state codes, fixtures, [`Probe`] methods, and wasm exports.

use crcbl_hal::{
    BufferDesc, BufferHandle, BufferImageCopy, BufferUsage, ClearValue, ColorAttachment,
    CommandBufferHandle, CommandEncoderDesc, CompositeAlpha, Extent3d, Format, ImageAspect,
    ImageHandle, ImageSubresourceLayers, ImageViewHandle, LoadOp, MemoryLocation, Offset3d,
    PresentInfo, PresentMode, QueueHandle, ReadbackDesc, ReadbackHandle, Rect2d, RenderPassDesc,
    StoreOp, SubmitInfo, SurfaceHandle, SwapchainDesc, SwapchainHandle,
};

use super::{PROBE_READBACK_SIZE, Probe, ReadbackState, probe_handle};

/// Nothing has been asked, or there is no channel to ask through.
pub const RECONFIGURE_UNASKED: u32 = 0;
/// The setup frame — a surface, a swapchain configured `Rgba8Unorm`, that same
/// swapchain *reconfigured* `Bgra8Unorm`, the acquired frame, the host buffer,
/// an encoder, a render pass that clears the acquired view to red, the copy, the
/// submit, the present, and the request — is on the stream, and no poll has been
/// issued.
pub const RECONFIGURE_REQUESTED: u32 = 1;
/// A [`poll_readback`](crate::StreamWriter::poll_readback) is out and its reply
/// has not arrived.
pub const RECONFIGURE_WAITING: u32 = 2;
/// The last poll was answered [`Pending`](crcbl_hal::ReadbackState::Pending):
/// the map has not resolved yet, so the next frame polls again.
pub const RECONFIGURE_PENDING: u32 = 3;
/// The bytes are in. [`shim::__crcbl_web_gpu_probe_reconfigure_bytes_ptr`] and
/// [`shim::__crcbl_web_gpu_probe_reconfigure_bytes_len`] carry them — 64×64
/// `Bgra8Unorm` texels, every one [`PROBE_RECONFIGURE_COLOR_BYTES`] if the
/// reconfigure re-ran `configure` with the new format. A stub that skipped it
/// leaves the swapchain `Rgba8Unorm` and reads back `[255, 0, 0, 255]` instead.
pub const RECONFIGURE_READY: u32 = 4;
/// The committed reply buffer would not decode, or answered a command nobody
/// asked; the reason is the [`DecodeError`](crate::DecodeError).
/// [`DISPATCH_UNDECODABLE`](crate::probe::DISPATCH_UNDECODABLE)'s twin.
pub const RECONFIGURE_UNDECODABLE: u32 = 5;
/// The browser refused the reconfigure readback and said why: a
/// [`Reply::ReadbackFailed`](crate::reply::Reply::ReadbackFailed) named this probe's poll. The reason is the
/// browser's own words, carried by
/// [`shim::__crcbl_web_gpu_probe_reconfigure_reason_ptr`] and
/// [`shim::__crcbl_web_gpu_probe_reconfigure_reason_len`].
///
/// **A settled code, not a step.** A readback is answered exactly once, so
/// nothing further is coming and the probe stops here instead of polling on
/// to the gate's deadline — which is what used to turn a named refusal into
/// a timeout.
pub const RECONFIGURE_FAILED: u32 = 6;
/// The colour the reconfigure probe clears the acquired frame to — opaque red,
/// `vec4<f32>(0.2, 0.4, 0.6, 1.0)`.
///
/// **Its own literal, and not [`PROBE_PRESENT_COLOR`](crate::probe::PROBE_PRESENT_COLOR).** Three distinct
/// mid-tones, chosen to be wrong in three different ways at once:
///
/// * **Distinct channels** are what makes the *byte order* observable — the
///   whole point of this probe — and three distinct values pin it harder than
///   red's one-versus-zero, which cannot tell `BGRA` from a channel-reversing
///   bug that also happens to swap the two zeroes.
/// * **Mid-tones** are what makes an *encode* observable. Red was a fixed point
///   of the sRGB transfer function, so a reconfigure that wrongly attached an
///   `-srgb` view format still read back `255` and passed. These do not:
///   unencoded they are `51, 102, 153`, and through an sRGB view they land near
///   `124, 170, 203`.
/// * **Neither format here is sRGB**, so the *correct* answer is the unencoded
///   one. This probe is not asserting an encode happens; it is asserting that
///   nothing encodes when nothing should.
///
/// Each component is an exact eighth-ish of full scale — `0.2 × 255 = 51`
/// exactly, and unorm conversion is round-to-nearest by specification on every
/// backend — so the bytes below can still be compared exactly rather than
/// within a tolerance.
pub const PROBE_RECONFIGURE_COLOR: [f32; 4] = [0.2, 0.4, 0.6, 1.0];
/// [`PROBE_RECONFIGURE_COLOR`] as the bytes a `Bgra8Unorm` texel holds — B, G, R,
/// A, so `[153, 102, 51, 255]`. THE OBSERVABLE: only a reconfigure that actually
/// re-ran `configure` with `Bgra8Unorm` produces these; a stub that skipped it
/// leaves the swapchain `Rgba8Unorm` and reads back `[51, 102, 153, 255]`
/// instead, and one that attached an sRGB view format reads back neither.
pub const PROBE_RECONFIGURE_COLOR_BYTES: [u8; 4] = [153, 102, 51, 255];
/// The surface the reconfigure probe creates on the page's canvas. `6 << 32`.
pub const PROBE_RECONFIGURE_SURFACE: SurfaceHandle = probe_handle(6 << 32);
/// The swapchain the reconfigure probe configures, then reconfigures. `6 << 32`.
pub const PROBE_RECONFIGURE_SWAPCHAIN: SwapchainHandle = probe_handle(6 << 32);
/// The descriptor the reconfigure probe first *creates* its swapchain with — a
/// 64×64 [`Format::Rgba8Unorm`] surface, `Fifo` and `Opaque`, on
/// [`PROBE_RECONFIGURE_SURFACE`]. [`probe_reconfigure_swapchain_desc`] is what it is
/// then reconfigured to.
#[must_use]
pub const fn probe_reconfigure_create_desc() -> SwapchainDesc<'static> {
    SwapchainDesc {
        label: Some("crcbl-webgpu reconfigure swapchain"),
        surface: PROBE_RECONFIGURE_SURFACE,
        format: Format::Rgba8Unorm,
        extent: (PROBE_READBACK_SIZE, PROBE_READBACK_SIZE),
        image_count: 2,
        present_mode: PresentMode::Fifo,
        composite_alpha: CompositeAlpha::Opaque,
    }
}
/// The descriptor the reconfigure probe *reconfigures* its swapchain to — the
/// create descriptor with the format changed to [`Format::Bgra8Unorm`]. The
/// format change is the whole point: the acquired frame comes back in BGRA byte
/// order, which is what [`PROBE_RECONFIGURE_COLOR_BYTES`] checks.
#[must_use]
pub const fn probe_reconfigure_swapchain_desc() -> SwapchainDesc<'static> {
    SwapchainDesc {
        format: Format::Bgra8Unorm,
        ..probe_reconfigure_create_desc()
    }
}
/// The image handle the acquired frame is filed under. `6 << 32`.
pub const PROBE_RECONFIGURE_IMAGE: ImageHandle = probe_handle(6 << 32);
/// The image-view handle the acquired frame's view is filed under, and the pass
/// clears. `6 << 32`.
pub const PROBE_RECONFIGURE_VIEW: ImageViewHandle = probe_handle(6 << 32);
/// The buffer handle the presented pixels are copied into and read back from.
/// `6 << 32`.
pub const PROBE_RECONFIGURE_BUFFER: BufferHandle = probe_handle(6 << 32);
/// The buffer the presented pixels are copied into and read back from — the
/// readback buffer's shape (`64 * 64 * 4` bytes, [`MemoryLocation::HostReadback`],
/// [`BufferUsage::TRANSFER_DST`]) under [`PROBE_RECONFIGURE_BUFFER`].
#[must_use]
pub const fn probe_reconfigure_buffer_desc() -> BufferDesc<'static> {
    BufferDesc {
        label: Some("crcbl-webgpu reconfigure buffer"),
        size: (PROBE_READBACK_SIZE as u64) * (PROBE_READBACK_SIZE as u64) * 4,
        usage: BufferUsage::TRANSFER_DST,
        memory: MemoryLocation::HostReadback,
    }
}
/// The queue the reconfigure probe names in its command encoder. `6 << 32`.
pub const PROBE_RECONFIGURE_QUEUE: QueueHandle = probe_handle(6 << 32);
/// The command buffer the reconfigure probe finishes its encoder into. `6 << 32`.
pub const PROBE_RECONFIGURE_COMMAND_BUFFER: CommandBufferHandle = probe_handle(6 << 32);
/// The in-flight readback the reconfigure probe requests and polls. `6 << 32`.
pub const PROBE_RECONFIGURE_READBACK: ReadbackHandle = probe_handle(6 << 32);
/// The image→buffer copy that moves the acquired-and-cleared pixels into the
/// readback buffer — tightly packed (`64 × 4 = 256` bytes per row), the whole
/// 64×64 mip-0 slice, under the reconfigure probe's own image and buffer handles.
/// [`probe_present_copy`](crate::probe::probe_present_copy)'s twin on the reconfigure handles.
#[must_use]
pub const fn probe_reconfigure_copy() -> BufferImageCopy {
    BufferImageCopy {
        buffer: PROBE_RECONFIGURE_BUFFER,
        buffer_offset: 0,
        buffer_row_length: 0,
        buffer_image_height: 0,
        image: PROBE_RECONFIGURE_IMAGE,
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
    /// Encode the reconfigure setup frame: [`request_present`](Self::request_present)'s
    /// frame with one command more — the swapchain is created `Rgba8Unorm`, then
    /// *reconfigured* `Bgra8Unorm` before the acquire, so the acquired frame comes
    /// back in BGRA byte order.
    ///
    /// **One frame, many commands, no reply.** It records the surface (naming the
    /// canvas `canvas_id` is the page's key for), the swapchain created
    /// [`Format::Rgba8Unorm`] ([`probe_reconfigure_create_desc`]), the *reconfigure*
    /// of that same swapchain to [`Format::Bgra8Unorm`]
    /// ([`probe_reconfigure_swapchain_desc`]), the acquire (a `getCurrentTexture`
    /// that now hands back a `Bgra8Unorm` texture under [`PROBE_RECONFIGURE_IMAGE`]),
    /// the host buffer, an encoder, a render pass that clears
    /// [`PROBE_RECONFIGURE_VIEW`] to red, the copy out, the finish, the submit, the
    /// present (a no-op) and the `request_readback` under [`PROBE_RECONFIGURE_READBACK`].
    ///
    /// **The reconfigure is the load-bearing command**: without it the acquired
    /// frame is `Rgba8Unorm` and reads red back as `[255, 0, 0, 255]`;
    /// with it the frame is `Bgra8Unorm` and the same red reads back as
    /// [`PROBE_RECONFIGURE_COLOR_BYTES`]. That byte-order difference is the whole
    /// observable — see [`shim::__crcbl_web_gpu_probe_reconfigure`].
    ///
    /// `false` until a device has opened, [`request_present`](Self::request_present)'s
    /// ordering rule.
    pub(super) fn request_reconfigure(&mut self, canvas_id: u32) -> bool {
        if self.opened().is_none() {
            return false;
        }
        let Some(channel) = self.channel() else {
            return false;
        };
        let encoded = channel
            .encode(|stream| {
                stream.create_surface(PROBE_RECONFIGURE_SURFACE, canvas_id);
                stream.create_swapchain(
                    PROBE_RECONFIGURE_SWAPCHAIN,
                    &probe_reconfigure_create_desc(),
                );
                stream.reconfigure_swapchain(
                    PROBE_RECONFIGURE_SWAPCHAIN,
                    &probe_reconfigure_swapchain_desc(),
                );
                stream.acquire_next_frame(
                    PROBE_RECONFIGURE_SWAPCHAIN,
                    PROBE_RECONFIGURE_IMAGE,
                    PROBE_RECONFIGURE_VIEW,
                );
                stream.create_buffer(PROBE_RECONFIGURE_BUFFER, &probe_reconfigure_buffer_desc());
                stream.create_command_encoder(&CommandEncoderDesc {
                    label: Some("crcbl-webgpu reconfigure encoder"),
                    queue: PROBE_RECONFIGURE_QUEUE,
                });
                let attachments = [ColorAttachment {
                    view: PROBE_RECONFIGURE_VIEW,
                    resolve: None,
                    load: LoadOp::Clear,
                    store: StoreOp::Store,
                    clear: ClearValue::color(PROBE_RECONFIGURE_COLOR),
                }];
                stream.begin_render_pass(&RenderPassDesc {
                    label: Some("crcbl-webgpu reconfigure clear"),
                    color_attachments: &attachments,
                    depth_stencil_attachment: None,
                    render_area: Rect2d::from_size(PROBE_READBACK_SIZE, PROBE_READBACK_SIZE),
                    timestamp_writes: None,
                    statistics_writes: None,
                });
                stream.end_render_pass();
                stream.copy_image_to_buffer(&probe_reconfigure_copy());
                stream.finish(PROBE_RECONFIGURE_COMMAND_BUFFER);
                stream.submit(&SubmitInfo::new(&[PROBE_RECONFIGURE_COMMAND_BUFFER]));
                stream.present(&PresentInfo {
                    swapchain: PROBE_RECONFIGURE_SWAPCHAIN,
                    waits: &[],
                    present_id: None,
                });
                stream.request_readback(
                    PROBE_RECONFIGURE_READBACK,
                    &ReadbackDesc {
                        label: Some("crcbl-webgpu reconfigure readback"),
                        buffer: PROBE_RECONFIGURE_BUFFER,
                        offset: 0,
                        size: probe_reconfigure_buffer_desc().size,
                        after: None,
                    },
                )
            })
            .is_some();
        if encoded {
            self.reconfig = ReadbackState::Requested;
        }
        encoded
    }
    /// Encode one [`poll_readback`](crate::StreamWriter::poll_readback) for the
    /// reconfigure's readback and register its wait, unless it is already waiting
    /// or ready — [`poll_present`](Self::poll_present)'s protocol on the
    /// reconfigure's handle.
    pub(super) fn poll_reconfigure(&mut self) -> bool {
        if !self.reconfig.can_poll() {
            return false;
        }
        let Some(channel) = self.channel() else {
            return false;
        };
        let Some(sequence) =
            channel.encode_awaited(|stream| stream.poll_readback(PROBE_RECONFIGURE_READBACK))
        else {
            return false;
        };
        self.reconfig = ReadbackState::Waiting { sequence };
        true
    }
    /// Drain, absorb, and report where the reconfigure readback has got to.
    pub(super) fn reconfigure_state(&mut self) -> u32 {
        if let Some(error) = self.drain() {
            self.reconfig = ReadbackState::Undecodable {
                reason: error.to_string(),
            };
            return RECONFIGURE_UNDECODABLE;
        }
        match &self.reconfig {
            ReadbackState::Unasked => RECONFIGURE_UNASKED,
            ReadbackState::Requested => RECONFIGURE_REQUESTED,
            ReadbackState::Waiting { .. } => RECONFIGURE_WAITING,
            ReadbackState::Pending => RECONFIGURE_PENDING,
            ReadbackState::Ready { .. } => RECONFIGURE_READY,
            ReadbackState::Failed { .. } => RECONFIGURE_FAILED,
            ReadbackState::Undecodable { .. } => RECONFIGURE_UNDECODABLE,
        }
    }
    /// The bytes the reconfigure readback came back with, or an empty slice if it
    /// has not.
    pub(super) fn reconfigure_bytes(&self) -> &[u8] {
        self.reconfig.bytes()
    }
}

pub(super) mod shim {
    use super::super::PROBE;

    /// Ask the page to reconfigure a swapchain and present a frame in the new
    /// format, and start reading it back on the device it opened.
    ///
    /// `1` when the setup frame — the surface, a swapchain configured `Rgba8Unorm`,
    /// that swapchain *reconfigured* `Bgra8Unorm`, the acquired frame, the host
    /// buffer, an encoder, a pass that clears the acquired view red, the copy,
    /// finish, submit, present and `request_readback` — is on the stream; `0` when
    /// no device has opened yet, the probe is re-entered, or another channel is
    /// installed.
    ///
    /// **This is the decisive observation point of the reconfigure arm.** A stub
    /// that skipped the reconfigure leaves the swapchain `Rgba8Unorm`, and reading
    /// red back as `[255, 0, 0, 255]` rather than
    /// [`PROBE_RECONFIGURE_COLOR_BYTES`](super::PROBE_RECONFIGURE_COLOR_BYTES) is how that
    /// shows: only a `configure` re-run with `Bgra8Unorm` hands back a frame whose
    /// red is the BGRA `[0, 0, 255, 255]`.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_reconfigure(canvas_id: u32) -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => u32::from(probe.request_reconfigure(canvas_id)),
            Err(_) => 0,
        })
    }
    /// Poll the reconfigure probe's in-flight readback, once, on the reply channel.
    ///
    /// `1` when a [`poll_readback`](crate::StreamWriter::poll_readback) is on the
    /// stream with its wait registered; `0` when there is nothing to poll for. A
    /// no-op until the previous poll is answered, so the gate can call it blindly.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_reconfigure_poll() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => u32::from(probe.poll_reconfigure()),
            Err(_) => 0,
        })
    }
    /// Drain the replies and report where the reconfigure probe's readback has got
    /// to — one of the `RECONFIGURE_*` codes.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_reconfigure_state() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => probe.reconfigure_state(),
            Err(_) => super::RECONFIGURE_UNASKED,
        })
    }
    /// Where the reason belonging to the last
    /// [`__crcbl_web_gpu_probe_reconfigure_state`] starts — the browser's words under
    /// [`RECONFIGURE_FAILED`](super::RECONFIGURE_FAILED), the decode error under
    /// [`RECONFIGURE_UNDECODABLE`](super::RECONFIGURE_UNDECODABLE), and empty otherwise.
    /// Allocates nothing.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_reconfigure_reason_ptr() -> *const u8 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => probe.reconfig.reason().as_ptr(),
            Err(_) => core::ptr::null(),
        })
    }
    /// How long that reason is, in UTF-8 bytes. Allocates nothing.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_reconfigure_reason_len() -> u32 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => u32::try_from(probe.reconfig.reason().len()).unwrap_or(u32::MAX),
            Err(_) => 0,
        })
    }
    /// A pointer into wasm memory to the bytes the reconfigure probe's readback
    /// came back with.
    ///
    /// Read [`__crcbl_web_gpu_probe_reconfigure_bytes_len`] bytes from here, and
    /// only once [`__crcbl_web_gpu_probe_reconfigure_state`] has answered
    /// [`RECONFIGURE_READY`](super::RECONFIGURE_READY). Nothing here grows wasm memory,
    /// so the pointer is stable until the next drain.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_reconfigure_bytes_ptr() -> *const u8 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => probe.reconfigure_bytes().as_ptr(),
            Err(_) => core::ptr::null(),
        })
    }
    /// How many bytes [`__crcbl_web_gpu_probe_reconfigure_bytes_ptr`] points at —
    /// the reconfigure probe's readback length, or `0` if it has not answered.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_reconfigure_bytes_len() -> u32 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => u32::try_from(probe.reconfigure_bytes().len()).unwrap_or(u32::MAX),
            Err(_) => 0,
        })
    }
}

#[cfg(test)]
mod tests;
