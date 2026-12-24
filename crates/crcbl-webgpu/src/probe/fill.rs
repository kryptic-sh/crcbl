//! Buffer-fill (`clearBuffer`) readback probe: state codes, fixtures, [`Probe`] methods, and wasm exports.

use crcbl_hal::{
    BindGroupDesc, BindGroupEntry, BindGroupHandle, BindGroupLayoutDesc, BindGroupLayoutEntry,
    BindGroupLayoutHandle, BindingFlags, BindingKind, BindingResource, BufferCopy, BufferDesc,
    BufferHandle, BufferUsage, CommandBufferHandle, CommandEncoderDesc, ComputePassDesc,
    ComputePipelineDesc, ComputePipelineHandle, MemoryLocation, PipelineLayoutDesc,
    PipelineLayoutHandle, QueueHandle, ReadbackDesc, ReadbackHandle, ShaderEntry, ShaderModuleDesc,
    ShaderModuleHandle, ShaderStages, SubmitInfo,
};

use super::{Probe, ReadbackState, probe_handle};

/// Nothing has been asked, or there is no channel to ask through.
pub const FILL_UNASKED: u32 = 0;
/// The setup frame — a dispatch that fills a storage buffer with the pattern, a
/// zero [`clear_buffer`](crate::StreamWriter::clear_buffer) over its first half,
/// the copy to a host buffer, the submit and the request — is on the stream,
/// and no poll has been issued.
pub const FILL_REQUESTED: u32 = 1;
/// A [`poll_readback`](crate::StreamWriter::poll_readback) is out and its reply
/// has not arrived.
pub const FILL_WAITING: u32 = 2;
/// The last poll was answered [`Pending`](crcbl_hal::ReadbackState::Pending):
/// the map has not resolved yet, so the next frame polls again.
pub const FILL_PENDING: u32 = 3;
/// The bytes are in. [`shim::__crcbl_web_gpu_probe_fill_bytes_ptr`] and
/// [`shim::__crcbl_web_gpu_probe_fill_bytes_len`] carry them — the gate checks
/// the first half is zero (the fill ran) and the second half is still
/// [`PROBE_FILL_PATTERN`] (the fill zeroed exactly its sub-range).
pub const FILL_READY: u32 = 4;
/// The committed reply buffer would not decode, or answered a command nobody
/// asked; the reason is the [`DecodeError`](crate::DecodeError).
/// [`COMPUTE_UNDECODABLE`](crate::probe::COMPUTE_UNDECODABLE)'s twin.
pub const FILL_UNDECODABLE: u32 = 5;
/// The browser refused the fill readback and said why: a
/// [`Reply::ReadbackFailed`](crate::reply::Reply::ReadbackFailed) named this probe's poll. The reason is the
/// browser's own words, carried by
/// [`shim::__crcbl_web_gpu_probe_fill_reason_ptr`] and
/// [`shim::__crcbl_web_gpu_probe_fill_reason_len`].
///
/// **A settled code, not a step.** A readback is answered exactly once, so
/// nothing further is coming and the probe stops here instead of polling on
/// to the gate's deadline — which is what used to turn a named refusal into
/// a timeout.
pub const FILL_FAILED: u32 = 6;
/// The 32-bit pattern the dispatch writes into every slot before the fill zeroes
/// half — `0xDEADBEEF`, a value a zero-initialised buffer cannot hold, so the
/// second half reading it back is proof the fill left it alone.
pub const PROBE_FILL_PATTERN: u32 = 0xDEAD_BEEF;
/// [`PROBE_FILL_PATTERN`] as the four little-endian bytes the buffer holds it as
/// — `[0xEF, 0xBE, 0xAD, 0xDE]`, what the gate checks the untouched half against.
pub const PROBE_FILL_PATTERN_BYTES: [u8; 4] = PROBE_FILL_PATTERN.to_le_bytes();
/// The number of `u32` slots the storage buffer holds and the dispatch fills —
/// `64`, so the buffer is `256` bytes, matching the shader's `@workgroup_size`.
pub const PROBE_FILL_SLOTS: u32 = 64;
/// The bytes the fill zeroes, from offset `0` — `128`, exactly half the
/// `256`-byte buffer, so the read-back proves the fill touched its range and no
/// more.
pub const PROBE_FILL_ZEROED_BYTES: u64 = 128;
/// The storage buffer the dispatch writes, the fill zeroes half of, and the copy
/// reads. `4 << 32`, index `2` — distinct from the copy chain's two buffers.
pub const PROBE_FILL_STORAGE_BUFFER: BufferHandle = probe_handle((4 << 32) | 2);
/// The storage buffer's descriptor: [`PROBE_FILL_SLOTS`] `u32`s (256 bytes),
/// [`BufferUsage::STORAGE`] (the dispatch's binding), [`BufferUsage::TRANSFER_DST`]
/// (the fill writes it) and [`BufferUsage::TRANSFER_SRC`] (it is copied from),
/// device-local.
#[must_use]
pub const fn probe_fill_storage_buffer_desc() -> BufferDesc<'static> {
    BufferDesc {
        label: Some("crcbl-webgpu fill storage buffer"),
        size: (PROBE_FILL_SLOTS as u64) * 4,
        usage: BufferUsage::STORAGE
            .union(BufferUsage::TRANSFER_DST)
            .union(BufferUsage::TRANSFER_SRC),
        memory: MemoryLocation::DeviceLocal,
    }
}
/// The host buffer the storage buffer is copied into and read back from. A
/// distinct [`BufferHandle`] at `4 << 32` with index `3`.
pub const PROBE_FILL_HOST_BUFFER: BufferHandle = probe_handle((4 << 32) | 3);
/// The host buffer's descriptor — the readback buffer's shape at
/// [`PROBE_FILL_SLOTS`] `u32`s.
#[must_use]
pub const fn probe_fill_host_buffer_desc() -> BufferDesc<'static> {
    BufferDesc {
        label: Some("crcbl-webgpu fill host buffer"),
        size: (PROBE_FILL_SLOTS as u64) * 4,
        usage: BufferUsage::TRANSFER_DST,
        memory: MemoryLocation::HostReadback,
    }
}
/// The compute WGSL: a `read_write` storage buffer whose every slot the shader
/// sets to [`PROBE_FILL_PATTERN`]. `@workgroup_size(64)` filled by
/// `dispatch(1, 1, 1)` — one 64-invocation workgroup for the 64 slots.
pub const PROBE_FILL_WGSL: &str = concat!(
    "@group(0) @binding(0) var<storage, read_write> out: array<u32>; ",
    "@compute @workgroup_size(64) fn main(@builtin(global_invocation_id) gid: vec3<u32>) ",
    "{ out[gid.x] = 0xDEADBEEFu; }"
);
/// The shader-module handle the fill probe's pipeline names. `4 << 32`, index
/// `1`.
pub const PROBE_FILL_SHADER_MODULE: ShaderModuleHandle = probe_handle((4 << 32) | 1);
/// The shader module the fill probe's frame creates. WGSL only, filed at
/// [`PROBE_FILL_SHADER_MODULE`].
pub const PROBE_FILL_SHADER_MODULE_DESC: ShaderModuleDesc<'static> = ShaderModuleDesc {
    label: Some("crcbl-webgpu fill shader"),
    spirv: &[],
    wgsl: Some(PROBE_FILL_WGSL),
    msl: None,
    dxil: &[],
};
/// The bind-group-layout handle the fill probe's pipeline is built against.
/// `4 << 32`, index `1`.
pub const PROBE_FILL_BIND_GROUP_LAYOUT: BindGroupLayoutHandle = probe_handle((4 << 32) | 1);
/// The one binding the fill probe's shader declares: a `read_write` storage
/// buffer at `@group(0) @binding(0)`, visible to compute.
pub const PROBE_FILL_BIND_GROUP_LAYOUT_ENTRIES: [BindGroupLayoutEntry; 1] =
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
/// The bind-group layout the fill probe's frame creates just before the group.
pub const PROBE_FILL_BIND_GROUP_LAYOUT_DESC: BindGroupLayoutDesc<'static> = BindGroupLayoutDesc {
    label: Some("crcbl-webgpu fill layout"),
    entries: &PROBE_FILL_BIND_GROUP_LAYOUT_ENTRIES,
};
/// The bind-group handle the fill probe binds at slot 0. `4 << 32`, index `1`.
pub const PROBE_FILL_BIND_GROUP: BindGroupHandle = probe_handle((4 << 32) | 1);
/// The one assignment the fill probe's bind group carries: the whole of
/// [`PROBE_FILL_STORAGE_BUFFER`] at binding 0.
pub const PROBE_FILL_BIND_GROUP_ENTRIES: [BindGroupEntry; 1] = [BindGroupEntry {
    binding: 0,
    array_index: 0,
    resource: BindingResource::whole_buffer(PROBE_FILL_STORAGE_BUFFER),
}];
/// The descriptor the fill probe's `create_bind_group` asks with.
pub const PROBE_FILL_BIND_GROUP_DESC: BindGroupDesc<'static> = BindGroupDesc {
    label: Some("crcbl-webgpu fill bind group"),
    layout: PROBE_FILL_BIND_GROUP_LAYOUT,
    entries: &PROBE_FILL_BIND_GROUP_ENTRIES,
    variable_count: None,
};
/// The pipeline-layout handle the fill probe's pipeline is built against.
/// `4 << 32`, index `1`.
pub const PROBE_FILL_PIPELINE_LAYOUT: PipelineLayoutHandle = probe_handle((4 << 32) | 1);
/// The one bind-group layout [`PROBE_FILL_PIPELINE_LAYOUT_DESC`] names.
pub const PROBE_FILL_PIPELINE_LAYOUT_BIND_GROUP_LAYOUTS: [BindGroupLayoutHandle; 1] =
    [PROBE_FILL_BIND_GROUP_LAYOUT];
/// The pipeline layout the fill probe's frame creates — the one bind-group
/// layout above, no push constants.
pub const PROBE_FILL_PIPELINE_LAYOUT_DESC: PipelineLayoutDesc<'static> = PipelineLayoutDesc {
    label: Some("crcbl-webgpu fill pipeline layout"),
    bind_group_layouts: &PROBE_FILL_PIPELINE_LAYOUT_BIND_GROUP_LAYOUTS,
    push_constants: None,
};
/// The compute-pipeline handle the fill probe binds. `4 << 32`, index `1`.
pub const PROBE_FILL_PIPELINE: ComputePipelineHandle = probe_handle((4 << 32) | 1);
/// The pipeline the fill probe binds and runs — `workgroup_size` `[64, 1, 1]`
/// matching the module's `@workgroup_size(64)`.
pub const PROBE_FILL_PIPELINE_DESC: ComputePipelineDesc<'static> = ComputePipelineDesc {
    label: Some("crcbl-webgpu fill pipeline"),
    layout: PROBE_FILL_PIPELINE_LAYOUT,
    compute: ShaderEntry {
        module: PROBE_FILL_SHADER_MODULE,
        entry_point: "main",
    },
    workgroup_size: [PROBE_FILL_SLOTS, 1, 1],
};
/// The queue the fill probe names in its command encoder. `4 << 32`, index `1`.
pub const PROBE_FILL_QUEUE: QueueHandle = probe_handle((4 << 32) | 1);
/// The command buffer the fill probe finishes its encoder into. `4 << 32`, index
/// `1`.
pub const PROBE_FILL_COMMAND_BUFFER: CommandBufferHandle = probe_handle((4 << 32) | 1);
/// The in-flight readback the fill probe requests and polls. `4 << 32`, index
/// `1`.
pub const PROBE_FILL_READBACK: ReadbackHandle = probe_handle((4 << 32) | 1);
/// The buffer→buffer copy that moves the filled storage buffer into the host
/// buffer — the whole 256 bytes from offset 0 to offset 0.
#[must_use]
pub const fn probe_fill_copy() -> BufferCopy {
    BufferCopy {
        src: PROBE_FILL_STORAGE_BUFFER,
        src_offset: 0,
        dst: PROBE_FILL_HOST_BUFFER,
        dst_offset: 0,
        size: (PROBE_FILL_SLOTS as u64) * 4,
    }
}

impl Probe {
    /// Encode the fill setup frame: a dispatch that fills a storage buffer with
    /// the pattern, a zero [`clear_buffer`](crate::StreamWriter::clear_buffer) over
    /// its first half, and the copy to a host buffer that is read back.
    ///
    /// **One frame, many commands, no reply** — [`request_compute`](Self::request_compute)'s
    /// shape with a `clear_buffer` recorded on the encoder after the compute pass
    /// closes and before the buffer→buffer copy. `false` until a device has
    /// opened, that method's ordering rule.
    pub(super) fn request_fill(&mut self) -> bool {
        if self.opened().is_none() {
            return false;
        }
        let Some(channel) = self.channel() else {
            return false;
        };
        let encoded = channel
            .encode(|stream| {
                stream.create_buffer(PROBE_FILL_STORAGE_BUFFER, &probe_fill_storage_buffer_desc());
                stream.create_buffer(PROBE_FILL_HOST_BUFFER, &probe_fill_host_buffer_desc());
                stream
                    .create_shader_module(PROBE_FILL_SHADER_MODULE, &PROBE_FILL_SHADER_MODULE_DESC);
                stream.create_bind_group_layout(
                    PROBE_FILL_BIND_GROUP_LAYOUT,
                    &PROBE_FILL_BIND_GROUP_LAYOUT_DESC,
                );
                stream.create_bind_group(PROBE_FILL_BIND_GROUP, &PROBE_FILL_BIND_GROUP_DESC);
                stream.create_pipeline_layout(
                    PROBE_FILL_PIPELINE_LAYOUT,
                    &PROBE_FILL_PIPELINE_LAYOUT_DESC,
                );
                stream.create_compute_pipeline(PROBE_FILL_PIPELINE, &PROBE_FILL_PIPELINE_DESC);
                stream.create_command_encoder(&CommandEncoderDesc {
                    label: Some("crcbl-webgpu fill encoder"),
                    queue: PROBE_FILL_QUEUE,
                });
                stream.begin_compute_pass(&ComputePassDesc {
                    label: Some("crcbl-webgpu fill pass"),
                    timestamp_writes: None,
                    statistics_writes: None,
                });
                stream.bind_compute_pipeline(PROBE_FILL_PIPELINE);
                stream.bind_group(0, PROBE_FILL_BIND_GROUP, &[], PROBE_FILL_PIPELINE_LAYOUT);
                stream.dispatch(1, 1, 1);
                stream.end_compute_pass();
                stream.clear_buffer(PROBE_FILL_STORAGE_BUFFER, 0, PROBE_FILL_ZEROED_BYTES);
                stream.copy_buffer_to_buffer(&probe_fill_copy());
                stream.finish(PROBE_FILL_COMMAND_BUFFER);
                stream.submit(&SubmitInfo::new(&[PROBE_FILL_COMMAND_BUFFER]));
                stream.request_readback(
                    PROBE_FILL_READBACK,
                    &ReadbackDesc {
                        label: Some("crcbl-webgpu fill readback"),
                        buffer: PROBE_FILL_HOST_BUFFER,
                        offset: 0,
                        size: probe_fill_host_buffer_desc().size,
                        after: None,
                    },
                )
            })
            .is_some();
        if encoded {
            self.fill = ReadbackState::Requested;
        }
        encoded
    }
    /// Encode one [`poll_readback`](crate::StreamWriter::poll_readback) for the
    /// fill probe's readback and register its wait, unless it is already waiting
    /// or ready — [`poll_compute`](Self::poll_compute)'s protocol on the fill
    /// probe's handle.
    pub(super) fn poll_fill(&mut self) -> bool {
        if !self.fill.can_poll() {
            return false;
        }
        let Some(channel) = self.channel() else {
            return false;
        };
        let Some(sequence) =
            channel.encode_awaited(|stream| stream.poll_readback(PROBE_FILL_READBACK))
        else {
            return false;
        };
        self.fill = ReadbackState::Waiting { sequence };
        true
    }
    /// Drain, absorb, and report where the fill probe's readback has got to.
    pub(super) fn fill_state(&mut self) -> u32 {
        if let Some(error) = self.drain() {
            self.fill = ReadbackState::Undecodable {
                reason: error.to_string(),
            };
            return FILL_UNDECODABLE;
        }
        match &self.fill {
            ReadbackState::Unasked => FILL_UNASKED,
            ReadbackState::Requested => FILL_REQUESTED,
            ReadbackState::Waiting { .. } => FILL_WAITING,
            ReadbackState::Pending => FILL_PENDING,
            ReadbackState::Ready { .. } => FILL_READY,
            ReadbackState::Failed { .. } => FILL_FAILED,
            ReadbackState::Undecodable { .. } => FILL_UNDECODABLE,
        }
    }
    /// The bytes the fill probe's readback came back with, or an empty slice if
    /// it has not.
    pub(super) fn fill_bytes(&self) -> &[u8] {
        self.fill.bytes()
    }
}

pub(super) mod shim {
    use super::super::PROBE;
    use super::FILL_UNASKED;

    /// Ask the page to run the fill probe — a dispatch that fills a storage buffer
    /// with a pattern, a zero [`clear_buffer`](crate::StreamWriter::clear_buffer)
    /// over its first half, and a copy to a host buffer — and start reading it
    /// back on the device it opened.
    ///
    /// `1` when the setup frame is on the stream; `0` when no device has opened
    /// yet, the probe is re-entered, or another channel is installed.
    ///
    /// **This observes `clearBuffer` zeroing exactly its sub-range**: the dispatch
    /// writes the whole buffer, the fill zeroes only the first half, so the read
    /// back is zero there and the pattern beyond — a stub `clearBuffer` leaves the
    /// pattern in the half that should be zero.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_fill() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => u32::from(probe.request_fill()),
            Err(_) => 0,
        })
    }
    /// Poll the fill probe's in-flight readback, once, on the reply channel.
    ///
    /// `1` when a [`poll_readback`](crate::StreamWriter::poll_readback) is on the
    /// stream with its wait registered; `0` when there is nothing to poll for. A
    /// no-op until the previous poll is answered, so the gate can call it blindly.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_fill_poll() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => u32::from(probe.poll_fill()),
            Err(_) => 0,
        })
    }
    /// Drain the replies and report where the fill probe's readback has got to —
    /// one of the `FILL_*` codes.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_fill_state() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => probe.fill_state(),
            Err(_) => super::FILL_UNASKED,
        })
    }
    /// Where the reason belonging to the last
    /// [`__crcbl_web_gpu_probe_fill_state`] starts — the browser's words under
    /// [`FILL_FAILED`](super::FILL_FAILED), the decode error under
    /// [`FILL_UNDECODABLE`](super::FILL_UNDECODABLE), and empty otherwise.
    /// Allocates nothing.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_fill_reason_ptr() -> *const u8 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => probe.fill.reason().as_ptr(),
            Err(_) => core::ptr::null(),
        })
    }
    /// How long that reason is, in UTF-8 bytes. Allocates nothing.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_fill_reason_len() -> u32 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => u32::try_from(probe.fill.reason().len()).unwrap_or(u32::MAX),
            Err(_) => 0,
        })
    }
    /// A pointer into wasm memory to the bytes the fill probe's readback came back
    /// with.
    ///
    /// Read [`__crcbl_web_gpu_probe_fill_bytes_len`] bytes from here, and only
    /// once [`__crcbl_web_gpu_probe_fill_state`] has answered
    /// [`FILL_READY`](super::FILL_READY). Nothing here grows wasm memory, so the
    /// pointer is stable until the next drain.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_fill_bytes_ptr() -> *const u8 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => probe.fill_bytes().as_ptr(),
            Err(_) => core::ptr::null(),
        })
    }
    /// How many bytes [`__crcbl_web_gpu_probe_fill_bytes_ptr`] points at — the
    /// fill probe's readback length, or `0` if it has not answered.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_fill_bytes_len() -> u32 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => u32::try_from(probe.fill_bytes().len()).unwrap_or(u32::MAX),
            Err(_) => 0,
        })
    }
}

#[cfg(test)]
mod tests;
