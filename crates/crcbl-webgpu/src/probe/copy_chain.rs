//! Buffer-image-image-buffer copy-chain readback probe: state codes, fixtures, [`Probe`] methods, and wasm exports.

use crcbl_hal::{
    Barriers, BindGroupDesc, BindGroupEntry, BindGroupHandle, BindGroupLayoutDesc,
    BindGroupLayoutEntry, BindGroupLayoutHandle, BindingFlags, BindingKind, BindingResource,
    BufferBarrier, BufferDesc, BufferHandle, BufferImageCopy, BufferUsage, CommandBufferHandle,
    CommandEncoderDesc, ComputePassDesc, ComputePipelineDesc, ComputePipelineHandle, Extent3d,
    Format, ImageAspect, ImageCopy, ImageDesc, ImageHandle, ImageSubresourceLayers, ImageType,
    ImageUsage, MemoryLocation, Offset3d, PipelineLayoutDesc, PipelineLayoutHandle, QueueHandle,
    ReadbackDesc, ReadbackHandle, ResourceState, ShaderEntry, ShaderModuleDesc, ShaderModuleHandle,
    ShaderStages, SubmitInfo,
};

use super::{Probe, ReadbackState, probe_handle};

/// Nothing has been asked, or there is no channel to ask through.
pub const COPY_CHAIN_UNASKED: u32 = 0;
/// The setup frame — a dispatch that fills a storage buffer with the red
/// pattern, the buffer→image, image→image and image→buffer copies, the submit
/// and the request — is on the stream, and no poll has been issued.
pub const COPY_CHAIN_REQUESTED: u32 = 1;
/// A [`poll_readback`](crate::StreamWriter::poll_readback) is out and its reply
/// has not arrived.
pub const COPY_CHAIN_WAITING: u32 = 2;
/// The last poll was answered [`Pending`](crcbl_hal::ReadbackState::Pending):
/// the map has not resolved yet, so the next frame polls again.
pub const COPY_CHAIN_PENDING: u32 = 3;
/// The bytes are in. [`shim::__crcbl_web_gpu_probe_copy_chain_bytes_ptr`] and
/// [`shim::__crcbl_web_gpu_probe_copy_chain_bytes_len`] carry them — 64×64
/// `Rgba8Unorm` texels, every one [`PROBE_COPY_CHAIN_PATTERN`] if both copies
/// ran, which is what proves `copyBufferToTexture` and `copyTextureToTexture`.
pub const COPY_CHAIN_READY: u32 = 4;
/// The committed reply buffer would not decode, or answered a command nobody
/// asked; the reason is the [`DecodeError`](crate::DecodeError).
/// [`DISPATCH_UNDECODABLE`](crate::probe::DISPATCH_UNDECODABLE)'s twin.
pub const COPY_CHAIN_UNDECODABLE: u32 = 5;
/// The browser refused the copy chain readback and said why: a
/// [`Reply::ReadbackFailed`](crate::reply::Reply::ReadbackFailed) named this probe's poll. The reason is the
/// browser's own words, carried by
/// [`shim::__crcbl_web_gpu_probe_copy_chain_reason_ptr`] and
/// [`shim::__crcbl_web_gpu_probe_copy_chain_reason_len`].
///
/// **A settled code, not a step.** A readback is answered exactly once, so
/// nothing further is coming and the probe stops here instead of polling on
/// to the gate's deadline — which is what used to turn a named refusal into
/// a timeout.
pub const COPY_CHAIN_FAILED: u32 = 6;
/// The 32-bit pattern the dispatch writes into every slot of the storage buffer
/// — opaque red as `Rgba8Unorm` little-endian bytes `[255, 0, 0, 255]`, a value
/// a zero-initialised buffer or texture cannot hold, so a red read-back is proof
/// the whole copy chain ran.
pub const PROBE_COPY_CHAIN_PATTERN: u32 = 0xFF00_00FF;
/// [`PROBE_COPY_CHAIN_PATTERN`] as the four little-endian bytes each texel holds
/// it as — `[255, 0, 0, 255]`, what the gate checks every 4-byte texel against.
pub const PROBE_COPY_CHAIN_PATTERN_BYTES: [u8; 4] = PROBE_COPY_CHAIN_PATTERN.to_le_bytes();
/// The side of the square textures the copy chain moves through.
///
/// **64, so a tightly-packed `Rgba8Unorm` row is `64 × 4 = 256` bytes** — already
/// the copy alignment WebGPU wants, exactly as [`PROBE_READBACK_SIZE`](crate::probe::PROBE_READBACK_SIZE) is chosen.
pub const PROBE_COPY_CHAIN_SIZE: u32 = 64;
/// The number of `u32` slots the storage buffer holds and the dispatch fills —
/// one per texel of a [`PROBE_COPY_CHAIN_SIZE`]² texture, `64 × 64 = 4096`.
pub const PROBE_COPY_CHAIN_SLOTS: u32 = PROBE_COPY_CHAIN_SIZE * PROBE_COPY_CHAIN_SIZE;
/// The storage buffer the dispatch writes and the buffer→image copy reads.
/// `4 << 32`, index `0`.
pub const PROBE_COPY_CHAIN_STORAGE_BUFFER: BufferHandle = probe_handle(4 << 32);
/// The storage buffer's descriptor: [`PROBE_COPY_CHAIN_SLOTS`] `u32`s (16 KiB),
/// [`BufferUsage::STORAGE`] (the dispatch's `read_write` binding) and
/// [`BufferUsage::TRANSFER_SRC`] (it is copied from), device-local.
#[must_use]
pub const fn probe_copychain_storage_buffer_desc() -> BufferDesc<'static> {
    BufferDesc {
        label: Some("crcbl-webgpu copychain storage buffer"),
        size: (PROBE_COPY_CHAIN_SLOTS as u64) * 4,
        usage: BufferUsage::STORAGE.union(BufferUsage::TRANSFER_SRC),
        memory: MemoryLocation::DeviceLocal,
    }
}
/// The host buffer the second texture is copied into and read back from. A
/// distinct [`BufferHandle`] from [`PROBE_COPY_CHAIN_STORAGE_BUFFER`] at `4 << 32`
/// with index `1`.
pub const PROBE_COPY_CHAIN_HOST_BUFFER: BufferHandle = probe_handle((4 << 32) | 1);
/// The host buffer's descriptor — the readback buffer's shape
/// ([`MemoryLocation::HostReadback`], [`BufferUsage::TRANSFER_DST`]) at
/// [`PROBE_COPY_CHAIN_SLOTS`] `u32`s.
#[must_use]
pub const fn probe_copychain_host_buffer_desc() -> BufferDesc<'static> {
    BufferDesc {
        label: Some("crcbl-webgpu copychain host buffer"),
        size: (PROBE_COPY_CHAIN_SLOTS as u64) * 4,
        usage: BufferUsage::TRANSFER_DST,
        memory: MemoryLocation::HostReadback,
    }
}
/// The first texture — the buffer→image copy's destination and the image→image
/// copy's source. `4 << 32`, index `0`.
pub const PROBE_COPY_CHAIN_IMAGE_A: ImageHandle = probe_handle(4 << 32);
/// The second texture — the image→image copy's destination and the image→buffer
/// copy's source. A distinct [`ImageHandle`] from [`PROBE_COPY_CHAIN_IMAGE_A`] at
/// `4 << 32` with index `1`.
pub const PROBE_COPY_CHAIN_IMAGE_B: ImageHandle = probe_handle((4 << 32) | 1);
/// The two textures' shared descriptor: [`PROBE_COPY_CHAIN_SIZE`]² `Rgba8Unorm`,
/// both [`ImageUsage::TRANSFER_DST`] (each is copied into) and
/// [`ImageUsage::TRANSFER_SRC`] (each is copied from).
#[must_use]
pub const fn probe_copychain_image_desc() -> ImageDesc<'static> {
    ImageDesc {
        label: Some("crcbl-webgpu copychain image"),
        image_type: ImageType::D2,
        extent: Extent3d::d2(PROBE_COPY_CHAIN_SIZE, PROBE_COPY_CHAIN_SIZE),
        format: Format::Rgba8Unorm,
        mip_levels: 1,
        samples: 1,
        usage: ImageUsage::TRANSFER_DST.union(ImageUsage::TRANSFER_SRC),
    }
}
/// The compute WGSL: a `read_write` storage buffer whose every slot the shader
/// sets to [`PROBE_COPY_CHAIN_PATTERN`].
///
/// **`@workgroup_size(64)` and `out[gid.x]`**: `dispatch(64, 1, 1)` runs 64
/// workgroups of 64 invocations, `4096` in all, and each writes its own slot, so
/// the 4096-`u32` buffer is filled exactly.
pub const PROBE_COPY_CHAIN_WGSL: &str = concat!(
    "@group(0) @binding(0) var<storage, read_write> out: array<u32>; ",
    "@compute @workgroup_size(64) fn main(@builtin(global_invocation_id) gid: vec3<u32>) ",
    "{ out[gid.x] = 0xFF0000FFu; }"
);
/// The shader-module handle the copy chain's pipeline names. `4 << 32`, index
/// `0`.
pub const PROBE_COPY_CHAIN_SHADER_MODULE: ShaderModuleHandle = probe_handle(4 << 32);
/// The shader module the copy chain's frame creates. WGSL only, filed at
/// [`PROBE_COPY_CHAIN_SHADER_MODULE`].
pub const PROBE_COPY_CHAIN_SHADER_MODULE_DESC: ShaderModuleDesc<'static> = ShaderModuleDesc {
    label: Some("crcbl-webgpu copychain shader"),
    spirv: &[],
    wgsl: Some(PROBE_COPY_CHAIN_WGSL),
    msl: None,
    dxil: &[],
};
/// The bind-group-layout handle the copy chain's pipeline is built against.
/// `4 << 32`, index `0`.
pub const PROBE_COPY_CHAIN_BIND_GROUP_LAYOUT: BindGroupLayoutHandle = probe_handle(4 << 32);
/// The one binding the copy chain's shader declares: a `read_write` storage
/// buffer at `@group(0) @binding(0)`, visible to compute.
pub const PROBE_COPY_CHAIN_BIND_GROUP_LAYOUT_ENTRIES: [BindGroupLayoutEntry; 1] =
    [BindGroupLayoutEntry {
        binding: 0,
        visibility: ShaderStages::COMPUTE,
        kind: BindingKind::StorageBuffer {
            read_only: false,
            dynamic: false,
            stride: 4,
        },
        count: 1,
        flags: BindingFlags::empty(),
    }];
/// The bind-group layout the copy chain's frame creates just before the group.
pub const PROBE_COPY_CHAIN_BIND_GROUP_LAYOUT_DESC: BindGroupLayoutDesc<'static> =
    BindGroupLayoutDesc {
        label: Some("crcbl-webgpu copychain layout"),
        entries: &PROBE_COPY_CHAIN_BIND_GROUP_LAYOUT_ENTRIES,
    };
/// The bind-group handle the copy chain binds at slot 0. `4 << 32`, index `0`.
pub const PROBE_COPY_CHAIN_BIND_GROUP: BindGroupHandle = probe_handle(4 << 32);
/// The one assignment the copy chain's bind group carries: the whole of
/// [`PROBE_COPY_CHAIN_STORAGE_BUFFER`] at binding 0.
pub const PROBE_COPY_CHAIN_BIND_GROUP_ENTRIES: [BindGroupEntry; 1] = [BindGroupEntry {
    binding: 0,
    array_index: 0,
    resource: BindingResource::whole_buffer(PROBE_COPY_CHAIN_STORAGE_BUFFER),
}];
/// The descriptor the copy chain's `create_bind_group` asks with.
pub const PROBE_COPY_CHAIN_BIND_GROUP_DESC: BindGroupDesc<'static> = BindGroupDesc {
    label: Some("crcbl-webgpu copychain bind group"),
    layout: PROBE_COPY_CHAIN_BIND_GROUP_LAYOUT,
    entries: &PROBE_COPY_CHAIN_BIND_GROUP_ENTRIES,
    variable_count: None,
};
/// The pipeline-layout handle the copy chain's pipeline is built against.
/// `4 << 32`, index `0`.
pub const PROBE_COPY_CHAIN_PIPELINE_LAYOUT: PipelineLayoutHandle = probe_handle(4 << 32);
/// The one bind-group layout [`PROBE_COPY_CHAIN_PIPELINE_LAYOUT_DESC`] names.
pub const PROBE_COPY_CHAIN_PIPELINE_LAYOUT_BIND_GROUP_LAYOUTS: [BindGroupLayoutHandle; 1] =
    [PROBE_COPY_CHAIN_BIND_GROUP_LAYOUT];
/// The pipeline layout the copy chain's frame creates — the one bind-group
/// layout above, no push constants.
pub const PROBE_COPY_CHAIN_PIPELINE_LAYOUT_DESC: PipelineLayoutDesc<'static> = PipelineLayoutDesc {
    label: Some("crcbl-webgpu copychain pipeline layout"),
    bind_group_layouts: &PROBE_COPY_CHAIN_PIPELINE_LAYOUT_BIND_GROUP_LAYOUTS,
    push_constants: None,
};
/// The compute-pipeline handle the copy chain binds. `4 << 32`, index `0`.
pub const PROBE_COPY_CHAIN_PIPELINE: ComputePipelineHandle = probe_handle(4 << 32);
/// The pipeline the copy chain binds and runs — `workgroup_size` `[64, 1, 1]`
/// matching the module's `@workgroup_size(64)`.
pub const PROBE_COPY_CHAIN_PIPELINE_DESC: ComputePipelineDesc<'static> = ComputePipelineDesc {
    label: Some("crcbl-webgpu copychain pipeline"),
    layout: PROBE_COPY_CHAIN_PIPELINE_LAYOUT,
    compute: ShaderEntry {
        module: PROBE_COPY_CHAIN_SHADER_MODULE,
        entry_point: "main",
    },
    workgroup_size: [64, 1, 1],
};
/// The queue the copy chain names in its command encoder. `4 << 32`, index `0`.
pub const PROBE_COPY_CHAIN_QUEUE: QueueHandle = probe_handle(4 << 32);
/// The command buffer the copy chain finishes its encoder into. `4 << 32`, index
/// `0`.
pub const PROBE_COPY_CHAIN_COMMAND_BUFFER: CommandBufferHandle = probe_handle(4 << 32);
/// The in-flight readback the copy chain requests and polls. `4 << 32`, index
/// `0`.
pub const PROBE_COPY_CHAIN_READBACK: ReadbackHandle = probe_handle(4 << 32);
/// The buffer→image copy that uploads the dispatch's red storage buffer into the
/// first texture — tightly packed (`0` row length and image height), the whole
/// mip-0 slice.
#[must_use]
pub const fn probe_copychain_buffer_to_image() -> BufferImageCopy {
    BufferImageCopy {
        buffer: PROBE_COPY_CHAIN_STORAGE_BUFFER,
        buffer_offset: 0,
        buffer_row_length: 0,
        buffer_image_height: 0,
        image: PROBE_COPY_CHAIN_IMAGE_A,
        image_subresource: ImageSubresourceLayers {
            aspect: ImageAspect::COLOR,
            mip: 0,
            base_layer: 0,
            layer_count: 1,
        },
        image_offset: Offset3d { x: 0, y: 0, z: 0 },
        image_extent: Extent3d::d2(PROBE_COPY_CHAIN_SIZE, PROBE_COPY_CHAIN_SIZE),
    }
}
/// The image→image copy that moves the first texture into the second — mip 0 to
/// mip 0, origin to origin, the whole slice.
#[must_use]
pub const fn probe_copychain_image_to_image() -> ImageCopy {
    ImageCopy {
        src: PROBE_COPY_CHAIN_IMAGE_A,
        src_subresource: ImageSubresourceLayers {
            aspect: ImageAspect::COLOR,
            mip: 0,
            base_layer: 0,
            layer_count: 1,
        },
        src_offset: Offset3d { x: 0, y: 0, z: 0 },
        dst: PROBE_COPY_CHAIN_IMAGE_B,
        dst_subresource: ImageSubresourceLayers {
            aspect: ImageAspect::COLOR,
            mip: 0,
            base_layer: 0,
            layer_count: 1,
        },
        dst_offset: Offset3d { x: 0, y: 0, z: 0 },
        extent: Extent3d::d2(PROBE_COPY_CHAIN_SIZE, PROBE_COPY_CHAIN_SIZE),
    }
}
/// The image→buffer copy that reads the second texture out into the host buffer
/// — tightly packed, the whole mip-0 slice.
#[must_use]
pub const fn probe_copychain_image_to_buffer() -> BufferImageCopy {
    BufferImageCopy {
        buffer: PROBE_COPY_CHAIN_HOST_BUFFER,
        buffer_offset: 0,
        buffer_row_length: 0,
        buffer_image_height: 0,
        image: PROBE_COPY_CHAIN_IMAGE_B,
        image_subresource: ImageSubresourceLayers {
            aspect: ImageAspect::COLOR,
            mip: 0,
            base_layer: 0,
            layer_count: 1,
        },
        image_offset: Offset3d { x: 0, y: 0, z: 0 },
        image_extent: Extent3d::d2(PROBE_COPY_CHAIN_SIZE, PROBE_COPY_CHAIN_SIZE),
    }
}

impl Probe {
    /// Encode the copy-chain setup frame: a dispatch that fills a storage buffer
    /// with the red pattern, then the buffer→image, image→image and image→buffer
    /// copies that carry it through two textures to a host buffer, read back.
    ///
    /// **One frame, many commands, no reply** — [`request_compute`](Self::request_compute)'s
    /// shape with three copies where that one has one. It records the two buffers,
    /// the two textures, the pipeline's four resources, a command encoder, a
    /// compute pass that binds, binds the storage group and dispatches
    /// `64×1×1` (4096 invocations for the 4096 slots), a `pipeline_barrier`
    /// (the documented no-op) between the dispatch and the first copy, the three
    /// copies, the finish, the submit, and the `request_readback` under
    /// [`PROBE_COPY_CHAIN_READBACK`]. None is answered, so it is
    /// [`encode`](crate::web::StreamChannel::encode); the poll is what is awaited.
    ///
    /// `false` until a device has opened, [`request_compute`](Self::request_compute)'s
    /// ordering rule — every command here is a device method.
    pub(super) fn request_copychain(&mut self) -> bool {
        if self.opened().is_none() {
            return false;
        }
        let Some(channel) = self.channel() else {
            return false;
        };
        let encoded = channel
            .encode(|stream| {
                stream.create_buffer(
                    PROBE_COPY_CHAIN_STORAGE_BUFFER,
                    &probe_copychain_storage_buffer_desc(),
                );
                stream.create_buffer(
                    PROBE_COPY_CHAIN_HOST_BUFFER,
                    &probe_copychain_host_buffer_desc(),
                );
                stream.create_image(PROBE_COPY_CHAIN_IMAGE_A, &probe_copychain_image_desc());
                stream.create_image(PROBE_COPY_CHAIN_IMAGE_B, &probe_copychain_image_desc());
                stream.create_shader_module(
                    PROBE_COPY_CHAIN_SHADER_MODULE,
                    &PROBE_COPY_CHAIN_SHADER_MODULE_DESC,
                );
                stream.create_bind_group_layout(
                    PROBE_COPY_CHAIN_BIND_GROUP_LAYOUT,
                    &PROBE_COPY_CHAIN_BIND_GROUP_LAYOUT_DESC,
                );
                stream.create_bind_group(
                    PROBE_COPY_CHAIN_BIND_GROUP,
                    &PROBE_COPY_CHAIN_BIND_GROUP_DESC,
                );
                stream.create_pipeline_layout(
                    PROBE_COPY_CHAIN_PIPELINE_LAYOUT,
                    &PROBE_COPY_CHAIN_PIPELINE_LAYOUT_DESC,
                );
                stream.create_compute_pipeline(
                    PROBE_COPY_CHAIN_PIPELINE,
                    &PROBE_COPY_CHAIN_PIPELINE_DESC,
                );
                stream.create_command_encoder(&CommandEncoderDesc {
                    label: Some("crcbl-webgpu copychain encoder"),
                    queue: PROBE_COPY_CHAIN_QUEUE,
                });
                stream.begin_compute_pass(&ComputePassDesc {
                    label: Some("crcbl-webgpu copychain pass"),
                    timestamp_writes: None,
                    statistics_writes: None,
                });
                stream.bind_compute_pipeline(PROBE_COPY_CHAIN_PIPELINE);
                stream.bind_group(
                    0,
                    PROBE_COPY_CHAIN_BIND_GROUP,
                    &[],
                    PROBE_COPY_CHAIN_PIPELINE_LAYOUT,
                );
                stream.dispatch(PROBE_COPY_CHAIN_SIZE, 1, 1);
                stream.end_compute_pass();
                // The documented no-op, sitting at the natural seam: the storage
                // buffer moves from the dispatch's `ShaderWrite` to the copy's
                // `TransferSrc`. The replayer records nothing (WebGPU tracks state
                // itself), so the readback still comes back red — which is what
                // proves a barrier mid-frame does not disturb replay.
                stream.pipeline_barrier(&Barriers {
                    buffers: &[BufferBarrier {
                        buffer: PROBE_COPY_CHAIN_STORAGE_BUFFER,
                        from: ResourceState::ShaderWrite,
                        to: ResourceState::TransferSrc,
                        queue_transfer: None,
                    }],
                    images: &[],
                    global: false,
                });
                stream.copy_buffer_to_image(&probe_copychain_buffer_to_image());
                stream.copy_image_to_image(&probe_copychain_image_to_image());
                stream.copy_image_to_buffer(&probe_copychain_image_to_buffer());
                stream.finish(PROBE_COPY_CHAIN_COMMAND_BUFFER);
                stream.submit(&SubmitInfo::new(&[PROBE_COPY_CHAIN_COMMAND_BUFFER]));
                stream.request_readback(
                    PROBE_COPY_CHAIN_READBACK,
                    &ReadbackDesc {
                        label: Some("crcbl-webgpu copychain readback"),
                        buffer: PROBE_COPY_CHAIN_HOST_BUFFER,
                        offset: 0,
                        size: probe_copychain_host_buffer_desc().size,
                        after: None,
                    },
                )
            })
            .is_some();
        if encoded {
            self.copychain = ReadbackState::Requested;
        }
        encoded
    }
    /// Encode one [`poll_readback`](crate::StreamWriter::poll_readback) for the
    /// copy chain's readback and register its wait, unless it is already waiting
    /// or ready — [`poll_compute`](Self::poll_compute)'s protocol on the copy
    /// chain's handle.
    pub(super) fn poll_copychain(&mut self) -> bool {
        if !self.copychain.can_poll() {
            return false;
        }
        let Some(channel) = self.channel() else {
            return false;
        };
        let Some(sequence) =
            channel.encode_awaited(|stream| stream.poll_readback(PROBE_COPY_CHAIN_READBACK))
        else {
            return false;
        };
        self.copychain = ReadbackState::Waiting { sequence };
        true
    }
    /// Drain, absorb, and report where the copy chain's readback has got to.
    pub(super) fn copychain_state(&mut self) -> u32 {
        if let Some(error) = self.drain() {
            self.copychain = ReadbackState::Undecodable {
                reason: error.to_string(),
            };
            return COPY_CHAIN_UNDECODABLE;
        }
        match &self.copychain {
            ReadbackState::Unasked => COPY_CHAIN_UNASKED,
            ReadbackState::Requested => COPY_CHAIN_REQUESTED,
            ReadbackState::Waiting { .. } => COPY_CHAIN_WAITING,
            ReadbackState::Pending => COPY_CHAIN_PENDING,
            ReadbackState::Ready { .. } => COPY_CHAIN_READY,
            ReadbackState::Failed { .. } => COPY_CHAIN_FAILED,
            ReadbackState::Undecodable { .. } => COPY_CHAIN_UNDECODABLE,
        }
    }
    /// The bytes the copy chain's readback came back with, or an empty slice if
    /// it has not.
    pub(super) fn copychain_bytes(&self) -> &[u8] {
        self.copychain.bytes()
    }
}

pub(super) mod shim {
    use super::super::PROBE;

    /// Ask the page to run the copy chain — a dispatch that fills a storage
    /// buffer red, a buffer→image copy into a texture, an image→image copy to a
    /// second texture, and an image→buffer copy out to a host buffer — and start
    /// reading it back on the device it opened.
    ///
    /// `1` when the setup frame is on the stream; `0` when no device has opened
    /// yet, the probe is re-entered, or another channel is installed.
    ///
    /// **This observes both new copies at once**: a fresh WebGPU texture is
    /// zero-initialised, so a red read-back can only come from the buffer→image
    /// AND image→image copies both running — a stub that skips either reads back
    /// zeros.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_copy_chain() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => u32::from(probe.request_copychain()),
            Err(_) => 0,
        })
    }
    /// Poll the copy chain's in-flight readback, once, on the reply channel.
    ///
    /// `1` when a [`poll_readback`](crate::StreamWriter::poll_readback) is on the
    /// stream with its wait registered; `0` when there is nothing to poll for. A
    /// no-op until the previous poll is answered, so the gate can call it blindly.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_copy_chain_poll() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => u32::from(probe.poll_copychain()),
            Err(_) => 0,
        })
    }
    /// Drain the replies and report where the copy chain's readback has got to —
    /// one of the `COPY_CHAIN_*` codes.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_copy_chain_state() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => probe.copychain_state(),
            Err(_) => super::COPY_CHAIN_UNASKED,
        })
    }
    /// Where the reason belonging to the last
    /// [`__crcbl_web_gpu_probe_copy_chain_state`] starts — the browser's words under
    /// [`COPY_CHAIN_FAILED`](super::COPY_CHAIN_FAILED), the decode error under
    /// [`COPY_CHAIN_UNDECODABLE`](super::COPY_CHAIN_UNDECODABLE), and empty otherwise.
    /// Allocates nothing.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_copy_chain_reason_ptr() -> *const u8 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => probe.copychain.reason().as_ptr(),
            Err(_) => core::ptr::null(),
        })
    }
    /// How long that reason is, in UTF-8 bytes. Allocates nothing.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_copy_chain_reason_len() -> u32 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => u32::try_from(probe.copychain.reason().len()).unwrap_or(u32::MAX),
            Err(_) => 0,
        })
    }
    /// A pointer into wasm memory to the bytes the copy chain's readback came back
    /// with.
    ///
    /// Read [`__crcbl_web_gpu_probe_copy_chain_bytes_len`] bytes from here, and
    /// only once [`__crcbl_web_gpu_probe_copy_chain_state`] has answered
    /// [`COPY_CHAIN_READY`](super::COPY_CHAIN_READY). Nothing here grows wasm
    /// memory, so the pointer is stable until the next drain.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_copy_chain_bytes_ptr() -> *const u8 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => probe.copychain_bytes().as_ptr(),
            Err(_) => core::ptr::null(),
        })
    }
    /// How many bytes [`__crcbl_web_gpu_probe_copy_chain_bytes_ptr`] points at —
    /// the copy chain's readback length, or `0` if it has not answered.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_copy_chain_bytes_len() -> u32 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => u32::try_from(probe.copychain_bytes().len()).unwrap_or(u32::MAX),
            Err(_) => 0,
        })
    }
}

#[cfg(test)]
mod tests;
