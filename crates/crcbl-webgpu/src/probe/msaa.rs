//! MSAA-resolve readback probe: state codes, fixtures, [`Probe`] methods, and wasm exports.

use crcbl_hal::{
    BufferDesc,
    BufferHandle,
    BufferImageCopy,
    BufferUsage,
    ClearValue,
    ColorAttachment,
    CommandBufferHandle,
    CommandEncoderDesc,
    Extent3d,
    Format,
    ImageAspect,
    ImageDesc,
    ImageHandle,
    ImageSubresourceLayers,
    ImageSubresourceRange,
    ImageType,
    ImageUsage,
    ImageViewDesc,
    ImageViewHandle,
    ImageViewType,
    LoadOp,
    MemoryLocation,
    Offset3d,
    QueueHandle,
    ReadbackDesc,
    ReadbackHandle,
    Rect2d,
    RenderPassDesc,
    StoreOp,
    SubmitInfo,
};

use super::{
    GatedReadbackState,
    PROBE_READBACK_SIZE,
    Probe,
    ReadbackState,
    probe_handle,
    unorm8,
};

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
/// [`DRAW_UNDECODABLE`](crate::probe::DRAW_UNDECODABLE)'s twin.
pub const MSAA_UNDECODABLE: u32 = 5;
/// The **device** reported a
/// [`max_sample_count`](crcbl_hal::Limits::max_sample_count) below
/// [`PROBE_MSAA_SAMPLES`], so nothing was encoded: there is no multisampled
/// colour target for a resolve to resolve from, and a frame that made a
/// single-sampled one instead would pass while proving nothing.
/// [`shim::__crcbl_web_gpu_probe_msaa_samples`] is what the device reported.
///
/// The one code here with no [`STENCIL_UNASKED`](crate::probe::STENCIL_UNASKED) counterpart, because it is the
/// one probe whose fixture the device can refuse to supply.
pub const MSAA_UNSUPPORTED: u32 = 6;
/// The browser refused the MSAA readback and said why: a
/// [`Reply::ReadbackFailed`](crate::reply::Reply::ReadbackFailed) named this probe's poll. The reason is the
/// browser's own words, carried by
/// [`shim::__crcbl_web_gpu_probe_msaa_reason_ptr`] and
/// [`shim::__crcbl_web_gpu_probe_msaa_reason_len`].
///
/// **A settled code, not a step.** A readback is answered exactly once, so
/// nothing further is coming and the probe stops here instead of polling on
/// to the gate's deadline — which is what used to turn a named refusal into
/// a timeout.
pub const MSAA_FAILED: u32 = 7;

// The MSAA-resolve probe (group AD): the one gate that shows a MULTISAMPLED PASS
// RESOLVING into the single-sampled view it named. Every handle it names is
// `10 << 32` — a generation past the stencil probe's `9 << 32` — so its seven live
// resources never land in another probe's slot in the shared page. It creates two
// images, two views and two buffers, which the three types that carry two here
// distinguish by index.
//
// It is here because `Capability::MsaaResolveAttachment` is declared supported on
// this backend and no native test can witness that: the seam suite
// (`exercise_msaa_resolve` in `crates/crcbl/tests/hal_seam_e2e/copies.rs`) is a native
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

impl Probe {
    /// What the opened device reported as its
    /// [`max_sample_count`](crcbl_hal::Limits::max_sample_count), or `0` if no
    /// device has opened.
    ///
    /// The number [`request_msaa`](Self::request_msaa) decides on, exported so a
    /// gate that finds [`MSAA_UNSUPPORTED`] can say what the device actually
    /// reported instead of guessing why.
    pub(super) fn msaa_samples(&self) -> u32 {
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
    pub(super) fn request_msaa(&mut self) -> bool {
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
    pub(super) fn poll_msaa(&mut self) -> bool {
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
    pub(super) fn msaa_state(&mut self) -> u32 {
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
    pub(super) fn msaa_bytes(&self) -> &[u8] {
        self.msaa.bytes()
    }
}

pub(super) mod shim {
    use super::super::PROBE;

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
}

#[cfg(test)]
mod tests;
