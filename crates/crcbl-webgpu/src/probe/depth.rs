//! Depth-plane clear and readback probe: state codes, fixtures, [`Probe`] methods, and wasm exports.

use crcbl_hal::{
    BufferDesc, BufferHandle, BufferImageCopy, BufferUsage, ClearValue, CommandBufferHandle,
    CommandEncoderDesc, DepthStencilAttachment, Extent3d, Format, ImageAspect, ImageDesc,
    ImageHandle, ImageSubresourceLayers, ImageSubresourceRange, ImageType, ImageUsage,
    ImageViewDesc, ImageViewHandle, ImageViewType, LoadOp, MemoryLocation, Offset3d, QueueHandle,
    ReadbackDesc, ReadbackHandle, Rect2d, RenderPassDesc, StoreOp, SubmitInfo,
};

use super::{PROBE_READBACK_SIZE, Probe, ReadbackState, probe_handle};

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
/// [`DRAW_UNDECODABLE`](crate::probe::DRAW_UNDECODABLE)'s twin.
pub const DEPTH_UNDECODABLE: u32 = 5;
/// The browser refused the depth readback and said why: a
/// [`Reply::ReadbackFailed`](crate::reply::Reply::ReadbackFailed) named this probe's poll. The reason is the
/// browser's own words, carried by
/// [`shim::__crcbl_web_gpu_probe_depth_reason_ptr`] and
/// [`shim::__crcbl_web_gpu_probe_depth_reason_len`].
///
/// **A settled code, not a step.** A readback is answered exactly once, so
/// nothing further is coming and the probe stops here instead of polling on
/// to the gate's deadline — which is what used to turn a named refusal into
/// a timeout.
pub const DEPTH_FAILED: u32 = 6;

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

impl Probe {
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
    pub(super) fn request_depth(&mut self) -> bool {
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
    pub(super) fn poll_depth(&mut self) -> bool {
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
    pub(super) fn depth_state(&mut self) -> u32 {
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
    pub(super) fn depth_bytes(&self) -> &[u8] {
        self.depth.bytes()
    }
}

pub(super) mod shim {
    use super::super::PROBE;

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
}

#[cfg(test)]
mod tests;
