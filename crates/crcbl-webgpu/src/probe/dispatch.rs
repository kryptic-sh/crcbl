//! Compute-dispatch readback probe: state codes, fixtures, [`Probe`] methods, and wasm exports.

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
pub const DISPATCH_UNASKED: u32 = 0;
/// The setup frame — the storage buffer, the host buffer, the pipeline's four
/// resources, a compute pass that binds and dispatches, the copy, the submit and
/// the request — is on the stream, and no poll has been issued.
pub const DISPATCH_REQUESTED: u32 = 1;
/// A [`poll_readback`](crate::StreamWriter::poll_readback) is out and its reply
/// has not arrived.
pub const DISPATCH_WAITING: u32 = 2;
/// The last poll was answered [`Pending`](crcbl_hal::ReadbackState::Pending):
/// the map has not resolved yet, so the next frame polls again.
pub const DISPATCH_PENDING: u32 = 3;
/// The bytes are in. [`shim::__crcbl_web_gpu_probe_dispatch_bytes_ptr`] and
/// [`shim::__crcbl_web_gpu_probe_dispatch_bytes_len`] carry them — 64 `u32`s the
/// dispatch wrote, which the gate checks are all [`PROBE_DISPATCH_PATTERN`] and
/// so proves the dispatch ran.
pub const DISPATCH_READY: u32 = 4;
/// The committed reply buffer would not decode, or answered a command nobody
/// asked; the reason is the [`DecodeError`](crate::DecodeError).
/// [`READBACK_UNDECODABLE`](crate::probe::READBACK_UNDECODABLE)'s twin.
pub const DISPATCH_UNDECODABLE: u32 = 5;
/// The browser refused the dispatch readback and said why: a
/// [`Reply::ReadbackFailed`](crate::reply::Reply::ReadbackFailed) named this probe's poll. The reason is the
/// browser's own words, carried by
/// [`shim::__crcbl_web_gpu_probe_dispatch_reason_ptr`] and
/// [`shim::__crcbl_web_gpu_probe_dispatch_reason_len`].
///
/// **A settled code, not a step.** A readback is answered exactly once, so
/// nothing further is coming and the probe stops here instead of polling on
/// to the gate's deadline — which is what used to turn a named refusal into
/// a timeout.
pub const DISPATCH_FAILED: u32 = 6;
/// The 32-bit pattern the compute shader writes into every slot of the storage
/// buffer — `0xDEADBEEF`, a value a zero-initialised buffer cannot hold, so a
/// readback of it is proof the dispatch ran.
pub const PROBE_DISPATCH_PATTERN: u32 = 0xDEAD_BEEF;
/// [`PROBE_DISPATCH_PATTERN`] as the four little-endian bytes the storage buffer
/// holds it as — what the gate checks every 4-byte word against.
pub const PROBE_DISPATCH_PATTERN_BYTES: [u8; 4] = PROBE_DISPATCH_PATTERN.to_le_bytes();
/// The number of `u32` slots the storage buffer holds and the dispatch fills.
///
/// **64, matching the shader's `@workgroup_size(64)`**: one `dispatch(1, 1, 1)`
/// launches a single 64-invocation workgroup, and `out[gid.x]` fills slots 0..64,
/// so the whole buffer is written by the one dispatch. `64 * 4 = 256` bytes, which
/// is also a tightly-packed copy the buffer→buffer path needs no alignment for.
pub const PROBE_DISPATCH_SLOTS: u32 = 64;
/// The storage buffer the dispatch writes and the copy reads. `3 << 32`,
/// index `0`.
pub const PROBE_DISPATCH_STORAGE_BUFFER: BufferHandle = probe_handle(3 << 32);
/// The storage buffer's descriptor: [`PROBE_DISPATCH_SLOTS`] `u32`s,
/// [`BufferUsage::STORAGE`] (the dispatch's `read_write` binding) and
/// [`BufferUsage::TRANSFER_SRC`] (it is copied from), device-local.
#[must_use]
pub const fn probe_dispatch_storage_buffer_desc() -> BufferDesc<'static> {
    BufferDesc {
        label: Some("crcbl-webgpu dispatch storage buffer"),
        size: (PROBE_DISPATCH_SLOTS as u64) * 4,
        usage: BufferUsage::STORAGE.union(BufferUsage::TRANSFER_SRC),
        memory: MemoryLocation::DeviceLocal,
    }
}
/// The host buffer the storage buffer is copied into and read back from. A
/// distinct handle from [`PROBE_DISPATCH_STORAGE_BUFFER`] — both are
/// [`BufferHandle`]s, so they cannot share bits the way two different kinds can —
/// at `3 << 32` with index `1`.
pub const PROBE_DISPATCH_HOST_BUFFER: BufferHandle = probe_handle((3 << 32) | 1);
/// The host buffer's descriptor — the readback buffer's shape
/// ([`MemoryLocation::HostReadback`], [`BufferUsage::TRANSFER_DST`]) at
/// [`PROBE_DISPATCH_SLOTS`] `u32`s, mirroring [`probe_draw_buffer_desc`](crate::probe::probe_draw_buffer_desc).
#[must_use]
pub const fn probe_dispatch_host_buffer_desc() -> BufferDesc<'static> {
    BufferDesc {
        label: Some("crcbl-webgpu dispatch host buffer"),
        size: (PROBE_DISPATCH_SLOTS as u64) * 4,
        usage: BufferUsage::TRANSFER_DST,
        memory: MemoryLocation::HostReadback,
    }
}
/// The compute WGSL: a `read_write` storage buffer whose every slot the shader
/// sets to [`PROBE_DISPATCH_PATTERN`].
///
/// **`@workgroup_size(64)` and `out[gid.x]`**: a single `dispatch(1, 1, 1)` runs
/// one 64-invocation workgroup, and each invocation writes its own slot, so the
/// 64-`u32` buffer is filled exactly. `main` is the entry point
/// [`PROBE_DISPATCH_PIPELINE_DESC`] names.
pub const PROBE_DISPATCH_WGSL: &str = concat!(
    "@group(0) @binding(0) var<storage, read_write> out: array<u32>; ",
    "@compute @workgroup_size(64) fn main(@builtin(global_invocation_id) gid: vec3<u32>) ",
    "{ out[gid.x] = 0xDEADBEEFu; }"
);
/// The shader-module handle the dispatch probe's pipeline names. `3 << 32`.
pub const PROBE_DISPATCH_SHADER_MODULE: ShaderModuleHandle = probe_handle(3 << 32);
/// The shader module the dispatch probe's frame creates. WGSL only, on
/// [`PROBE_GRAPHICS_SHADER_MODULE_DESC`](crate::probe::PROBE_GRAPHICS_SHADER_MODULE_DESC)'s terms, filed at
/// [`PROBE_DISPATCH_SHADER_MODULE`].
pub const PROBE_DISPATCH_SHADER_MODULE_DESC: ShaderModuleDesc<'static> = ShaderModuleDesc {
    label: Some("crcbl-webgpu dispatch shader"),
    spirv: &[],
    wgsl: Some(PROBE_DISPATCH_WGSL),
    msl: None,
    dxil: &[],
};
/// The bind-group-layout handle the dispatch pipeline is built against. `3 << 32`.
pub const PROBE_DISPATCH_BIND_GROUP_LAYOUT: BindGroupLayoutHandle = probe_handle(3 << 32);
/// The one binding the dispatch's shader declares: a `read_write` storage buffer
/// at `@group(0) @binding(0)`, visible to compute. `read_only: false` is the
/// interesting value — it is what makes the buffer writable by the dispatch.
pub const PROBE_DISPATCH_BIND_GROUP_LAYOUT_ENTRIES: [BindGroupLayoutEntry; 1] =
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
/// The bind-group layout the dispatch's frame creates just before the group.
pub const PROBE_DISPATCH_BIND_GROUP_LAYOUT_DESC: BindGroupLayoutDesc<'static> =
    BindGroupLayoutDesc {
        label: Some("crcbl-webgpu dispatch layout"),
        entries: &PROBE_DISPATCH_BIND_GROUP_LAYOUT_ENTRIES,
    };
/// The bind-group handle the dispatch binds at slot 0. `3 << 32`.
pub const PROBE_DISPATCH_BIND_GROUP: BindGroupHandle = probe_handle(3 << 32);
/// The one assignment the dispatch's bind group carries: the whole of
/// [`PROBE_DISPATCH_STORAGE_BUFFER`] at binding 0.
pub const PROBE_DISPATCH_BIND_GROUP_ENTRIES: [BindGroupEntry; 1] = [BindGroupEntry {
    binding: 0,
    array_index: 0,
    resource: BindingResource::whole_buffer(PROBE_DISPATCH_STORAGE_BUFFER),
}];
/// The descriptor the dispatch's `create_bind_group` asks with: the layout above
/// and the storage buffer bound whole.
pub const PROBE_DISPATCH_BIND_GROUP_DESC: BindGroupDesc<'static> = BindGroupDesc {
    label: Some("crcbl-webgpu dispatch bind group"),
    layout: PROBE_DISPATCH_BIND_GROUP_LAYOUT,
    entries: &PROBE_DISPATCH_BIND_GROUP_ENTRIES,
    variable_count: None,
};
/// The pipeline-layout handle the dispatch pipeline is built against. `3 << 32`.
pub const PROBE_DISPATCH_PIPELINE_LAYOUT: PipelineLayoutHandle = probe_handle(3 << 32);
/// The one bind-group layout [`PROBE_DISPATCH_PIPELINE_LAYOUT_DESC`] names.
pub const PROBE_DISPATCH_PIPELINE_LAYOUT_BIND_GROUP_LAYOUTS: [BindGroupLayoutHandle; 1] =
    [PROBE_DISPATCH_BIND_GROUP_LAYOUT];
/// The pipeline layout the dispatch's frame creates — the one bind-group layout
/// above, no push constants.
pub const PROBE_DISPATCH_PIPELINE_LAYOUT_DESC: PipelineLayoutDesc<'static> = PipelineLayoutDesc {
    label: Some("crcbl-webgpu dispatch pipeline layout"),
    bind_group_layouts: &PROBE_DISPATCH_PIPELINE_LAYOUT_BIND_GROUP_LAYOUTS,
    push_constants: None,
};
/// The compute-pipeline handle the dispatch binds. `3 << 32`.
pub const PROBE_DISPATCH_PIPELINE: ComputePipelineHandle = probe_handle(3 << 32);
/// The pipeline the dispatch binds and runs.
///
/// **`workgroup_size` is `[64, 1, 1]`, matching the module's
/// `@workgroup_size(64)`.** The replayer drops the field — WebGPU reads the real
/// value from the module — so it is chosen to agree with the shader, exactly as
/// [`PROBE_COMPUTE_PIPELINE_DESC`](crate::probe::PROBE_COMPUTE_PIPELINE_DESC) does. `compute.module` is
/// [`PROBE_DISPATCH_SHADER_MODULE`] and `layout` is
/// [`PROBE_DISPATCH_PIPELINE_LAYOUT`], the two ids resolved into two tables.
pub const PROBE_DISPATCH_PIPELINE_DESC: ComputePipelineDesc<'static> = ComputePipelineDesc {
    label: Some("crcbl-webgpu dispatch pipeline"),
    layout: PROBE_DISPATCH_PIPELINE_LAYOUT,
    compute: ShaderEntry {
        module: PROBE_DISPATCH_SHADER_MODULE,
        entry_point: "main",
    },
    workgroup_size: [PROBE_DISPATCH_SLOTS, 1, 1],
};
/// The queue the dispatch probe names in its command encoder. `3 << 32` —
/// carried, not used to pick a queue: WebGPU has one implicit queue.
pub const PROBE_DISPATCH_QUEUE: QueueHandle = probe_handle(3 << 32);
/// The command buffer the dispatch probe finishes its encoder into. `3 << 32`.
pub const PROBE_DISPATCH_COMMAND_BUFFER: CommandBufferHandle = probe_handle(3 << 32);
/// The in-flight readback the dispatch probe requests and polls. `3 << 32`.
pub const PROBE_DISPATCH_READBACK: ReadbackHandle = probe_handle(3 << 32);
/// The buffer→buffer copy that moves the dispatch's storage output into the host
/// buffer — the whole 256 bytes from offset 0 to offset 0.
#[must_use]
pub const fn probe_dispatch_copy() -> BufferCopy {
    BufferCopy {
        src: PROBE_DISPATCH_STORAGE_BUFFER,
        src_offset: 0,
        dst: PROBE_DISPATCH_HOST_BUFFER,
        dst_offset: 0,
        size: (PROBE_DISPATCH_SLOTS as u64) * 4,
    }
}

impl Probe {
    /// Encode the dispatch setup frame: a compute pipeline that writes a storage
    /// buffer, a pass that binds and dispatches it, and the copy to a host buffer
    /// that is read back.
    ///
    /// **One frame, many commands, no reply** — [`request_draw`](Self::request_draw)'s
    /// shape on the compute path. It records the two buffers, the pipeline's four
    /// resources (shader, bind-group layout, bind group, pipeline layout, and the
    /// pipeline itself), a command encoder, a compute pass that **binds
    /// [`PROBE_DISPATCH_PIPELINE`], binds the storage buffer's group and
    /// dispatches `1×1×1`** (one 64-invocation workgroup filling the 64 slots), the
    /// buffer→buffer copy, the finish, the submit, and the `request_readback` under
    /// [`PROBE_DISPATCH_READBACK`]. None is answered — every handle is
    /// caller-allocated — so it is [`encode`](crate::web::StreamChannel::encode); the poll is
    /// what is awaited.
    ///
    /// `false` until a device has opened, [`request_draw`](Self::request_draw)'s
    /// ordering rule — every command here is a device method.
    pub(super) fn request_compute(&mut self) -> bool {
        if self.opened().is_none() {
            return false;
        }
        let Some(channel) = self.channel() else {
            return false;
        };
        let encoded = channel
            .encode(|stream| {
                stream.create_buffer(
                    PROBE_DISPATCH_STORAGE_BUFFER,
                    &probe_dispatch_storage_buffer_desc(),
                );
                stream.create_buffer(
                    PROBE_DISPATCH_HOST_BUFFER,
                    &probe_dispatch_host_buffer_desc(),
                );
                stream.create_shader_module(
                    PROBE_DISPATCH_SHADER_MODULE,
                    &PROBE_DISPATCH_SHADER_MODULE_DESC,
                );
                stream.create_bind_group_layout(
                    PROBE_DISPATCH_BIND_GROUP_LAYOUT,
                    &PROBE_DISPATCH_BIND_GROUP_LAYOUT_DESC,
                );
                stream
                    .create_bind_group(PROBE_DISPATCH_BIND_GROUP, &PROBE_DISPATCH_BIND_GROUP_DESC);
                stream.create_pipeline_layout(
                    PROBE_DISPATCH_PIPELINE_LAYOUT,
                    &PROBE_DISPATCH_PIPELINE_LAYOUT_DESC,
                );
                stream.create_compute_pipeline(
                    PROBE_DISPATCH_PIPELINE,
                    &PROBE_DISPATCH_PIPELINE_DESC,
                );
                stream.create_command_encoder(&CommandEncoderDesc {
                    label: Some("crcbl-webgpu dispatch encoder"),
                    queue: PROBE_DISPATCH_QUEUE,
                });
                stream.begin_compute_pass(&ComputePassDesc {
                    label: Some("crcbl-webgpu dispatch pass"),
                    timestamp_writes: None,
                    statistics_writes: None,
                });
                stream.bind_compute_pipeline(PROBE_DISPATCH_PIPELINE);
                stream.bind_group(
                    0,
                    PROBE_DISPATCH_BIND_GROUP,
                    &[],
                    PROBE_DISPATCH_PIPELINE_LAYOUT,
                );
                stream.dispatch(1, 1, 1);
                stream.end_compute_pass();
                stream.copy_buffer_to_buffer(&probe_dispatch_copy());
                stream.finish(PROBE_DISPATCH_COMMAND_BUFFER);
                stream.submit(&SubmitInfo::new(&[PROBE_DISPATCH_COMMAND_BUFFER]));
                stream.request_readback(
                    PROBE_DISPATCH_READBACK,
                    &ReadbackDesc {
                        label: Some("crcbl-webgpu dispatch readback"),
                        buffer: PROBE_DISPATCH_HOST_BUFFER,
                        offset: 0,
                        size: probe_dispatch_host_buffer_desc().size,
                        after: None,
                    },
                )
            })
            .is_some();
        if encoded {
            self.compute = ReadbackState::Requested;
        }
        encoded
    }
    /// Encode one [`poll_readback`](crate::StreamWriter::poll_readback) for the
    /// dispatch's readback and register its wait, unless it is already waiting or
    /// ready — [`poll_draw`](Self::poll_draw)'s protocol on the dispatch's handle.
    pub(super) fn poll_compute(&mut self) -> bool {
        if !self.compute.can_poll() {
            return false;
        }
        let Some(channel) = self.channel() else {
            return false;
        };
        let Some(sequence) =
            channel.encode_awaited(|stream| stream.poll_readback(PROBE_DISPATCH_READBACK))
        else {
            return false;
        };
        self.compute = ReadbackState::Waiting { sequence };
        true
    }
    /// Drain, absorb, and report where the dispatch readback has got to.
    pub(super) fn compute_state(&mut self) -> u32 {
        if let Some(error) = self.drain() {
            self.compute = ReadbackState::Undecodable {
                reason: error.to_string(),
            };
            return DISPATCH_UNDECODABLE;
        }
        match &self.compute {
            ReadbackState::Unasked => DISPATCH_UNASKED,
            ReadbackState::Requested => DISPATCH_REQUESTED,
            ReadbackState::Waiting { .. } => DISPATCH_WAITING,
            ReadbackState::Pending => DISPATCH_PENDING,
            ReadbackState::Ready { .. } => DISPATCH_READY,
            ReadbackState::Failed { .. } => DISPATCH_FAILED,
            ReadbackState::Undecodable { .. } => DISPATCH_UNDECODABLE,
        }
    }
    /// The bytes the dispatch readback came back with, or an empty slice if it
    /// has not.
    pub(super) fn compute_bytes(&self) -> &[u8] {
        self.compute.bytes()
    }
}

pub(super) mod shim {
    use super::super::PROBE;

    /// Ask the page to run a compute dispatch that writes a known pattern into a
    /// storage buffer and start reading it back on the device it opened.
    ///
    /// `1` when the setup frame — the two buffers, the pipeline's four resources,
    /// an encoder, a compute pass that binds and dispatches, the copy, finish,
    /// submit and `request_readback` — is on the stream; `0` when no device has
    /// opened yet, the probe is re-entered, or another channel is installed.
    ///
    /// **This is the decisive observation point of the dispatch arms**: a fresh
    /// WebGPU buffer is zero-initialised, so a readback of
    /// [`PROBE_DISPATCH_PATTERN`](super::PROBE_DISPATCH_PATTERN) can only come from
    /// a `dispatchWorkgroups` that actually ran — a stub that skips the dispatch
    /// reads back zeros.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_dispatch() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => u32::from(probe.request_compute()),
            Err(_) => 0,
        })
    }
    /// Poll the dispatch's in-flight readback, once, on the reply channel.
    ///
    /// `1` when a [`poll_readback`](crate::StreamWriter::poll_readback) is on the
    /// stream with its wait registered; `0` when there is nothing to poll for — no
    /// dispatch requested, a poll already unanswered, or the bytes already in — or
    /// when the channel would not take it. A no-op until the previous poll is
    /// answered, so the gate can call it blindly each frame.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_dispatch_poll() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => u32::from(probe.poll_compute()),
            Err(_) => 0,
        })
    }
    /// Drain the replies and report where the dispatch readback has got to — one
    /// of the `DISPATCH_*` codes.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_dispatch_state() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => probe.compute_state(),
            Err(_) => super::DISPATCH_UNASKED,
        })
    }
    /// Where the reason belonging to the last
    /// [`__crcbl_web_gpu_probe_dispatch_state`] starts — the browser's words under
    /// [`DISPATCH_FAILED`](super::DISPATCH_FAILED), the decode error under
    /// [`DISPATCH_UNDECODABLE`](super::DISPATCH_UNDECODABLE), and empty otherwise.
    /// Allocates nothing.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_dispatch_reason_ptr() -> *const u8 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => probe.compute.reason().as_ptr(),
            Err(_) => core::ptr::null(),
        })
    }
    /// How long that reason is, in UTF-8 bytes. Allocates nothing.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_dispatch_reason_len() -> u32 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => u32::try_from(probe.compute.reason().len()).unwrap_or(u32::MAX),
            Err(_) => 0,
        })
    }
    /// A pointer into wasm memory to the bytes the dispatch readback came back
    /// with.
    ///
    /// Read [`__crcbl_web_gpu_probe_dispatch_bytes_len`] bytes from here, and only
    /// once [`__crcbl_web_gpu_probe_dispatch_state`] has answered
    /// [`DISPATCH_READY`](super::DISPATCH_READY): before that the length is `0` and
    /// this points at an empty buffer. Nothing here grows wasm memory, so the
    /// pointer is stable until the next drain.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_dispatch_bytes_ptr() -> *const u8 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => probe.compute_bytes().as_ptr(),
            Err(_) => core::ptr::null(),
        })
    }
    /// How many bytes [`__crcbl_web_gpu_probe_dispatch_bytes_ptr`] points at — the
    /// dispatch readback's length, or `0` if it has not answered.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_dispatch_bytes_len() -> u32 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => u32::try_from(probe.compute_bytes().len()).unwrap_or(u32::MAX),
            Err(_) => 0,
        })
    }
}

#[cfg(test)]
mod tests;
