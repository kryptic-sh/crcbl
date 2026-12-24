//! Indirect compute-dispatch readback probe: state codes, fixtures, [`Probe`] methods, and wasm exports.

use crcbl_hal::{
    BindGroupDesc, BindGroupEntry, BindGroupHandle, BindGroupLayoutDesc, BindGroupLayoutEntry,
    BindGroupLayoutHandle, BindingResource, BufferCopy, BufferDesc, BufferHandle, BufferUsage,
    CommandBufferHandle, CommandEncoderDesc, ComputePassDesc, ComputePipelineDesc,
    ComputePipelineHandle, MemoryLocation, PipelineLayoutDesc, PipelineLayoutHandle, QueueHandle,
    ReadbackDesc, ReadbackHandle, ShaderEntry, ShaderModuleDesc, ShaderModuleHandle, SubmitInfo,
};

use super::{PROBE_DISPATCH_BIND_GROUP_LAYOUT_ENTRIES, Probe, ReadbackState, probe_handle};

/// Nothing has been asked, or there is no channel to ask through.
pub const DISPATCH_INDIRECT_UNASKED: u32 = 0;
/// The setup frame — the storage buffer, the host buffer, the indirect-args
/// buffer, the pipeline's four resources, the
/// [`write_buffer`](crate::StreamWriter::write_buffer) that fills the args, a
/// compute pass that binds and dispatches *off that buffer*, the copy, the
/// submit and the request — is on the stream, and no poll has been issued.
pub const DISPATCH_INDIRECT_REQUESTED: u32 = 1;
/// A [`poll_readback`](crate::StreamWriter::poll_readback) is out and its reply
/// has not arrived.
pub const DISPATCH_INDIRECT_WAITING: u32 = 2;
/// The last poll was answered [`Pending`](crcbl_hal::ReadbackState::Pending):
/// the map has not resolved yet, so the next frame polls again.
pub const DISPATCH_INDIRECT_PENDING: u32 = 3;
/// The bytes are in.
/// [`shim::__crcbl_web_gpu_probe_dispatch_indirect_bytes_ptr`] and
/// [`shim::__crcbl_web_gpu_probe_dispatch_indirect_bytes_len`] carry them —
/// [`PROBE_DISPATCH_INDIRECT_SLOTS`] `u32`s holding the tally described at
/// [`PROBE_DISPATCH_INDIRECT_WGSL`], which the gate reads the three workgroup
/// counts back out of and holds against
/// [`PROBE_DISPATCH_INDIRECT_COUNTS`].
pub const DISPATCH_INDIRECT_READY: u32 = 4;
/// The committed reply buffer would not decode, or answered a command nobody
/// asked; the reason is the [`DecodeError`](crate::DecodeError).
/// [`COMPUTE_UNDECODABLE`](crate::probe::COMPUTE_UNDECODABLE)'s twin.
pub const DISPATCH_INDIRECT_UNDECODABLE: u32 = 5;
/// The browser refused the indirect dispatch's readback and said why: a
/// [`Reply::ReadbackFailed`](crate::reply::Reply::ReadbackFailed) named this probe's poll. The reason is the
/// browser's own words, carried by
/// [`shim::__crcbl_web_gpu_probe_dispatch_indirect_reason_ptr`] and
/// [`shim::__crcbl_web_gpu_probe_dispatch_indirect_reason_len`].
///
/// **A settled code, not a step.** A readback is answered exactly once, so
/// nothing further is coming and the probe stops here instead of polling on
/// to the gate's deadline — which is what used to turn a named refusal into
/// a timeout.
pub const DISPATCH_INDIRECT_FAILED: u32 = 6;
/// The three workgroup counts the args buffer names and the dispatch must use.
///
/// **Not all ones, and all three different.** A driver or a replayer that
/// ignored the buffer and dispatched `1×1×1` is the failure this probe exists to
/// catch, so `1×1×1` has to be a *wrong* answer; three different counts also
/// make a transposed or broadcast pair of axes wrong rather than
/// indistinguishable. Each is well under
/// [`PROBE_DISPATCH_INDIRECT_AXIS_SLOTS`], so every workgroup's tally mark lands
/// inside its own axis's region.
pub const PROBE_DISPATCH_INDIRECT_COUNTS: [u32; 3] = [5, 3, 2];
/// The slot every workgroup increments, so the readback carries how many ran —
/// the product of [`PROBE_DISPATCH_INDIRECT_COUNTS`], which is what pins the
/// three counts to one grid rather than to their three maxima.
pub const PROBE_DISPATCH_INDIRECT_TOTAL_SLOT: u32 = 0;
/// How many slots each axis's tally region holds.
///
/// The region is longer than the count it records on purpose: the slots past the
/// count stay at their zero-initialised value, and the gate asserts they do. That
/// is what makes a dispatch of *more* workgroups than were asked for a failure
/// and not just a longer run of marks.
pub const PROBE_DISPATCH_INDIRECT_AXIS_SLOTS: u32 = 16;
/// Where the X, Y and Z tally regions start. Workgroup `(x, y, z)` marks
/// `PROBE_DISPATCH_INDIRECT_BASES[0] + x` and its two siblings.
///
/// The X region opens on the slot after
/// [`PROBE_DISPATCH_INDIRECT_TOTAL_SLOT`] and each region follows the last by
/// [`PROBE_DISPATCH_INDIRECT_AXIS_SLOTS`]; the values are spelled out rather
/// than derived because the WGSL below spells them out too — it is a string, so
/// it cannot read a constant — and this file's
/// `the_indirect_dispatch_shader_marks_the_slots_the_layout_names` test is what
/// holds the two halves and the derivation to each other.
pub const PROBE_DISPATCH_INDIRECT_BASES: [u32; 3] = [1, 17, 33];
/// The number of `u32` slots the storage buffer holds: the total counter, the
/// three axis tallies, and a tail past the last of them that must come back
/// zero. `64 * 4 = 256` bytes, a tightly-packed buffer→buffer copy.
pub const PROBE_DISPATCH_INDIRECT_SLOTS: u32 = 64;
/// The 32-bit value a workgroup writes into each of its three tally slots — a
/// value a zero-initialised buffer cannot hold, so a mark is proof a workgroup
/// with that index ran.
pub const PROBE_DISPATCH_INDIRECT_MARK: u32 = 0x00C0_FFEE;
/// [`PROBE_DISPATCH_INDIRECT_MARK`] as the four little-endian bytes a slot holds
/// it as — what the gate checks a marked slot against.
pub const PROBE_DISPATCH_INDIRECT_MARK_BYTES: [u8; 4] = PROBE_DISPATCH_INDIRECT_MARK.to_le_bytes();
/// Where in the args buffer the real workgroup counts live, and the offset
/// [`dispatch_indirect`](crate::StreamWriter::dispatch_indirect) is given.
///
/// **Deliberately not zero, and what sits at zero is deliberately `1, 1, 1`.**
/// A replayer that dropped the offset would read the decoy at the start of the
/// buffer and dispatch one workgroup — the exact failure the tally makes
/// visible — instead of reading past the end and erroring in a way that would
/// have been noticed anyway. A multiple of four, which is what WebGPU requires
/// of `dispatchWorkgroupsIndirect`'s offset.
pub const PROBE_DISPATCH_INDIRECT_ARGS_OFFSET: u64 = 16;
/// The args buffer's contents: a `1, 1, 1` decoy at offset 0, then the real
/// `VkDispatchIndirectCommand` — `workgroupCountX`, `Y`, `Z` — at
/// [`PROBE_DISPATCH_INDIRECT_ARGS_OFFSET`], as the little-endian bytes WebGPU's
/// `dispatchWorkgroupsIndirect` reads.
///
/// The trailing word pads the write to a length `queue.writeBuffer` accepts, as
/// [`PROBE_INDIRECT_INDEX_BYTES`](crate::probe::PROBE_INDIRECT_INDEX_BYTES)'s fourth index does.
pub const PROBE_DISPATCH_INDIRECT_ARGS_BYTES: [u8; 32] = [
    1, 0, 0, 0, // decoy workgroupCountX = 1
    1, 0, 0, 0, // decoy workgroupCountY = 1
    1, 0, 0, 0, // decoy workgroupCountZ = 1
    0, 0, 0, 0, // decoy padding
    5, 0, 0, 0, // workgroupCountX = PROBE_DISPATCH_INDIRECT_COUNTS[0]
    3, 0, 0, 0, // workgroupCountY = PROBE_DISPATCH_INDIRECT_COUNTS[1]
    2, 0, 0, 0, // workgroupCountZ = PROBE_DISPATCH_INDIRECT_COUNTS[2]
    0, 0, 0, 0, // padding
];
/// The compute WGSL: one invocation per workgroup, tallying which workgroup
/// indices ran.
///
/// **`@workgroup_size(1)` and `@builtin(workgroup_id)`**, so that what the shader
/// records is the workgroup grid itself and nothing about an invocation grid on
/// top of it. Each workgroup increments the counter at
/// [`PROBE_DISPATCH_INDIRECT_TOTAL_SLOT`] and writes
/// [`PROBE_DISPATCH_INDIRECT_MARK`] into one slot of each axis region —
/// `x` marks [`PROBE_DISPATCH_INDIRECT_BASES`]`[0] + x`, and `y` and `z` theirs.
/// Reading the marks back gives the three counts the browser dispatched, and the
/// counter gives their product.
///
/// **`array<atomic<u32>>` and never a plain `array<u32>`**: every workgroup with
/// the same `x` writes the same X slot, so the writes genuinely race. The value
/// written is the same from every one of them, but a non-atomic racing write is
/// undefined in WGSL's memory model whatever the value, and an atomic store
/// costs nothing here. `main` is the entry point
/// [`PROBE_DISPATCH_INDIRECT_PIPELINE_DESC`] names.
pub const PROBE_DISPATCH_INDIRECT_WGSL: &str = concat!(
    "@group(0) @binding(0) var<storage, read_write> out: array<atomic<u32>>; ",
    "@compute @workgroup_size(1) fn main(@builtin(workgroup_id) wid: vec3<u32>) { ",
    "atomicAdd(&out[0u], 1u); ",
    "atomicStore(&out[1u + wid.x], 0xc0ffeeu); ",
    "atomicStore(&out[17u + wid.y], 0xc0ffeeu); ",
    "atomicStore(&out[33u + wid.z], 0xc0ffeeu); }"
);
/// The storage buffer the dispatched workgroups tally into and the copy reads.
/// `13 << 32`, index `0`.
pub const PROBE_DISPATCH_INDIRECT_STORAGE_BUFFER: BufferHandle = probe_handle(13 << 32);
/// The storage buffer's descriptor: [`PROBE_DISPATCH_INDIRECT_SLOTS`] `u32`s,
/// [`BufferUsage::STORAGE`] (the shader's `read_write` binding) and
/// [`BufferUsage::TRANSFER_SRC`] (it is copied from), device-local.
#[must_use]
pub const fn probe_dispatch_indirect_storage_buffer_desc() -> BufferDesc<'static> {
    BufferDesc {
        label: Some("crcbl-webgpu indirect dispatch storage buffer"),
        size: (PROBE_DISPATCH_INDIRECT_SLOTS as u64) * 4,
        usage: BufferUsage::STORAGE.union(BufferUsage::TRANSFER_SRC),
        memory: MemoryLocation::DeviceLocal,
    }
}
/// The host buffer the tally is copied into and read back from. `13 << 32`,
/// index `1`.
pub const PROBE_DISPATCH_INDIRECT_HOST_BUFFER: BufferHandle = probe_handle((13 << 32) | 1);
/// The host buffer's descriptor — the readback buffer's shape
/// ([`MemoryLocation::HostReadback`], [`BufferUsage::TRANSFER_DST`]) at
/// [`PROBE_DISPATCH_INDIRECT_SLOTS`] `u32`s, mirroring
/// [`probe_dispatch_host_buffer_desc`](crate::probe::probe_dispatch_host_buffer_desc).
#[must_use]
pub const fn probe_dispatch_indirect_host_buffer_desc() -> BufferDesc<'static> {
    BufferDesc {
        label: Some("crcbl-webgpu indirect dispatch host buffer"),
        size: (PROBE_DISPATCH_INDIRECT_SLOTS as u64) * 4,
        usage: BufferUsage::TRANSFER_DST,
        memory: MemoryLocation::HostReadback,
    }
}
/// The indirect-args buffer `write_buffer` fills and `dispatch_indirect` reads.
/// `13 << 32`, index `2`.
pub const PROBE_DISPATCH_INDIRECT_ARGS_BUFFER: BufferHandle = probe_handle((13 << 32) | 2);
/// The args buffer — [`PROBE_DISPATCH_INDIRECT_ARGS_BYTES`] on the device,
/// [`BufferUsage::INDIRECT`] so it can back the dispatch and
/// [`BufferUsage::TRANSFER_DST`] so `queue.writeBuffer` can fill it.
#[must_use]
pub const fn probe_dispatch_indirect_args_buffer_desc() -> BufferDesc<'static> {
    BufferDesc {
        label: Some("crcbl-webgpu indirect dispatch args buffer"),
        size: PROBE_DISPATCH_INDIRECT_ARGS_BYTES.len() as u64,
        usage: BufferUsage::INDIRECT.union(BufferUsage::TRANSFER_DST),
        memory: MemoryLocation::DeviceLocal,
    }
}
/// The shader-module handle the indirect dispatch's pipeline names. `13 << 32`.
pub const PROBE_DISPATCH_INDIRECT_SHADER_MODULE: ShaderModuleHandle = probe_handle(13 << 32);
/// The shader module the indirect dispatch's frame creates. WGSL only, on
/// [`PROBE_DISPATCH_SHADER_MODULE_DESC`](crate::probe::PROBE_DISPATCH_SHADER_MODULE_DESC)'s terms.
pub const PROBE_DISPATCH_INDIRECT_SHADER_MODULE_DESC: ShaderModuleDesc<'static> =
    ShaderModuleDesc {
        label: Some("crcbl-webgpu indirect dispatch shader"),
        spirv: &[],
        wgsl: Some(PROBE_DISPATCH_INDIRECT_WGSL),
        msl: None,
        dxil: &[],
    };
/// The bind-group-layout handle the indirect dispatch's pipeline is built
/// against. `13 << 32`.
pub const PROBE_DISPATCH_INDIRECT_BIND_GROUP_LAYOUT: BindGroupLayoutHandle = probe_handle(13 << 32);
/// The one binding the shader declares: a `read_write` storage buffer at
/// `@group(0) @binding(0)`, visible to compute —
/// [`PROBE_DISPATCH_BIND_GROUP_LAYOUT_ENTRIES`]'s shape, on this probe's own
/// buffer.
pub const PROBE_DISPATCH_INDIRECT_BIND_GROUP_LAYOUT_ENTRIES: [BindGroupLayoutEntry; 1] =
    PROBE_DISPATCH_BIND_GROUP_LAYOUT_ENTRIES;
/// The bind-group layout the indirect dispatch's frame creates just before the
/// group.
pub const PROBE_DISPATCH_INDIRECT_BIND_GROUP_LAYOUT_DESC: BindGroupLayoutDesc<'static> =
    BindGroupLayoutDesc {
        label: Some("crcbl-webgpu indirect dispatch layout"),
        entries: &PROBE_DISPATCH_INDIRECT_BIND_GROUP_LAYOUT_ENTRIES,
    };
/// The bind-group handle the indirect dispatch binds at slot 0. `13 << 32`.
pub const PROBE_DISPATCH_INDIRECT_BIND_GROUP: BindGroupHandle = probe_handle(13 << 32);
/// The one assignment the bind group carries: the whole of
/// [`PROBE_DISPATCH_INDIRECT_STORAGE_BUFFER`] at binding 0.
pub const PROBE_DISPATCH_INDIRECT_BIND_GROUP_ENTRIES: [BindGroupEntry; 1] = [BindGroupEntry {
    binding: 0,
    array_index: 0,
    resource: BindingResource::whole_buffer(PROBE_DISPATCH_INDIRECT_STORAGE_BUFFER),
}];
/// The descriptor the indirect dispatch's `create_bind_group` asks with.
pub const PROBE_DISPATCH_INDIRECT_BIND_GROUP_DESC: BindGroupDesc<'static> = BindGroupDesc {
    label: Some("crcbl-webgpu indirect dispatch bind group"),
    layout: PROBE_DISPATCH_INDIRECT_BIND_GROUP_LAYOUT,
    entries: &PROBE_DISPATCH_INDIRECT_BIND_GROUP_ENTRIES,
    variable_count: None,
};
/// The pipeline-layout handle the indirect dispatch's pipeline is built against.
/// `13 << 32`.
pub const PROBE_DISPATCH_INDIRECT_PIPELINE_LAYOUT: PipelineLayoutHandle = probe_handle(13 << 32);
/// The one bind-group layout
/// [`PROBE_DISPATCH_INDIRECT_PIPELINE_LAYOUT_DESC`] names.
pub const PROBE_DISPATCH_INDIRECT_PIPELINE_LAYOUT_BIND_GROUP_LAYOUTS: [BindGroupLayoutHandle; 1] =
    [PROBE_DISPATCH_INDIRECT_BIND_GROUP_LAYOUT];
/// The pipeline layout the indirect dispatch's frame creates — the one
/// bind-group layout above, no push constants.
pub const PROBE_DISPATCH_INDIRECT_PIPELINE_LAYOUT_DESC: PipelineLayoutDesc<'static> =
    PipelineLayoutDesc {
        label: Some("crcbl-webgpu indirect dispatch pipeline layout"),
        bind_group_layouts: &PROBE_DISPATCH_INDIRECT_PIPELINE_LAYOUT_BIND_GROUP_LAYOUTS,
        push_constants: None,
    };
/// The compute-pipeline handle the indirect dispatch binds. `13 << 32`.
pub const PROBE_DISPATCH_INDIRECT_PIPELINE: ComputePipelineHandle = probe_handle(13 << 32);
/// The pipeline the indirect dispatch binds and runs.
///
/// **`workgroup_size` is `[1, 1, 1]`, matching the module's
/// `@workgroup_size(1)`.** The replayer drops the field — WebGPU reads the real
/// value from the module — so it is chosen to agree with the shader, exactly as
/// [`PROBE_DISPATCH_PIPELINE_DESC`](crate::probe::PROBE_DISPATCH_PIPELINE_DESC) does.
pub const PROBE_DISPATCH_INDIRECT_PIPELINE_DESC: ComputePipelineDesc<'static> =
    ComputePipelineDesc {
        label: Some("crcbl-webgpu indirect dispatch pipeline"),
        layout: PROBE_DISPATCH_INDIRECT_PIPELINE_LAYOUT,
        compute: ShaderEntry {
            module: PROBE_DISPATCH_INDIRECT_SHADER_MODULE,
            entry_point: "main",
        },
        workgroup_size: [1, 1, 1],
    };
/// The queue the indirect dispatch names in its command encoder. `13 << 32`.
pub const PROBE_DISPATCH_INDIRECT_QUEUE: QueueHandle = probe_handle(13 << 32);
/// The command buffer the indirect dispatch finishes its encoder into.
/// `13 << 32`.
pub const PROBE_DISPATCH_INDIRECT_COMMAND_BUFFER: CommandBufferHandle = probe_handle(13 << 32);
/// The in-flight readback the indirect dispatch requests and polls. `13 << 32`.
pub const PROBE_DISPATCH_INDIRECT_READBACK: ReadbackHandle = probe_handle(13 << 32);
/// The buffer→buffer copy that moves the tally into the host buffer — the whole
/// of it, from offset 0 to offset 0.
#[must_use]
pub const fn probe_dispatch_indirect_copy() -> BufferCopy {
    BufferCopy {
        src: PROBE_DISPATCH_INDIRECT_STORAGE_BUFFER,
        src_offset: 0,
        dst: PROBE_DISPATCH_INDIRECT_HOST_BUFFER,
        dst_offset: 0,
        size: (PROBE_DISPATCH_INDIRECT_SLOTS as u64) * 4,
    }
}

impl Probe {
    /// Encode the indirect-dispatch setup frame:
    /// [`request_compute`](Self::request_compute)'s frame with the workgroup
    /// counts moved off the command and into a buffer.
    ///
    /// **One frame, many commands, no reply.** It records the storage buffer, the
    /// host buffer and the args buffer ([`BufferUsage::INDIRECT`]), the pipeline's
    /// four resources, then **fills the args with
    /// [`write_buffer`](crate::StreamWriter::write_buffer)** —
    /// [`PROBE_DISPATCH_INDIRECT_ARGS_BYTES`], whose real counts sit at
    /// [`PROBE_DISPATCH_INDIRECT_ARGS_OFFSET`] behind a `1, 1, 1` decoy. A command
    /// encoder, a compute pass that binds [`PROBE_DISPATCH_INDIRECT_PIPELINE`],
    /// binds the storage buffer's group and records
    /// [`dispatch_indirect`](crate::StreamWriter::dispatch_indirect) reading the
    /// args at that offset. The buffer→buffer copy, the finish, the submit, and
    /// the `request_readback` under [`PROBE_DISPATCH_INDIRECT_READBACK`] close it.
    ///
    /// The write is recorded before the encoder so `queue.writeBuffer` is ordered
    /// on the queue ahead of the submit that reads the buffer, as
    /// [`request_indirect`](Self::request_indirect) does.
    ///
    /// None is answered — every handle is caller-allocated — so it is
    /// [`encode`](StreamChannel::encode); the poll is what is awaited.
    ///
    /// `false` until a device has opened, [`request_draw`](Self::request_draw)'s
    /// ordering rule — every command here is a device method.
    pub(super) fn request_dispatch_indirect(&mut self) -> bool {
        if self.opened().is_none() {
            return false;
        }
        let Some(channel) = self.channel() else {
            return false;
        };
        let encoded = channel
            .encode(|stream| {
                stream.create_buffer(
                    PROBE_DISPATCH_INDIRECT_STORAGE_BUFFER,
                    &probe_dispatch_indirect_storage_buffer_desc(),
                );
                stream.create_buffer(
                    PROBE_DISPATCH_INDIRECT_HOST_BUFFER,
                    &probe_dispatch_indirect_host_buffer_desc(),
                );
                stream.create_buffer(
                    PROBE_DISPATCH_INDIRECT_ARGS_BUFFER,
                    &probe_dispatch_indirect_args_buffer_desc(),
                );
                stream.create_shader_module(
                    PROBE_DISPATCH_INDIRECT_SHADER_MODULE,
                    &PROBE_DISPATCH_INDIRECT_SHADER_MODULE_DESC,
                );
                stream.create_bind_group_layout(
                    PROBE_DISPATCH_INDIRECT_BIND_GROUP_LAYOUT,
                    &PROBE_DISPATCH_INDIRECT_BIND_GROUP_LAYOUT_DESC,
                );
                stream.create_bind_group(
                    PROBE_DISPATCH_INDIRECT_BIND_GROUP,
                    &PROBE_DISPATCH_INDIRECT_BIND_GROUP_DESC,
                );
                stream.create_pipeline_layout(
                    PROBE_DISPATCH_INDIRECT_PIPELINE_LAYOUT,
                    &PROBE_DISPATCH_INDIRECT_PIPELINE_LAYOUT_DESC,
                );
                stream.create_compute_pipeline(
                    PROBE_DISPATCH_INDIRECT_PIPELINE,
                    &PROBE_DISPATCH_INDIRECT_PIPELINE_DESC,
                );
                stream.write_buffer(
                    PROBE_DISPATCH_INDIRECT_ARGS_BUFFER,
                    0,
                    &PROBE_DISPATCH_INDIRECT_ARGS_BYTES,
                );
                stream.create_command_encoder(&CommandEncoderDesc {
                    label: Some("crcbl-webgpu indirect dispatch encoder"),
                    queue: PROBE_DISPATCH_INDIRECT_QUEUE,
                });
                stream.begin_compute_pass(&ComputePassDesc {
                    label: Some("crcbl-webgpu indirect dispatch pass"),
                    timestamp_writes: None,
                    statistics_writes: None,
                });
                stream.bind_compute_pipeline(PROBE_DISPATCH_INDIRECT_PIPELINE);
                stream.bind_group(
                    0,
                    PROBE_DISPATCH_INDIRECT_BIND_GROUP,
                    &[],
                    PROBE_DISPATCH_INDIRECT_PIPELINE_LAYOUT,
                );
                stream.dispatch_indirect(
                    PROBE_DISPATCH_INDIRECT_ARGS_BUFFER,
                    PROBE_DISPATCH_INDIRECT_ARGS_OFFSET,
                );
                stream.end_compute_pass();
                stream.copy_buffer_to_buffer(&probe_dispatch_indirect_copy());
                stream.finish(PROBE_DISPATCH_INDIRECT_COMMAND_BUFFER);
                stream.submit(&SubmitInfo::new(&[PROBE_DISPATCH_INDIRECT_COMMAND_BUFFER]));
                stream.request_readback(
                    PROBE_DISPATCH_INDIRECT_READBACK,
                    &ReadbackDesc {
                        label: Some("crcbl-webgpu indirect dispatch readback"),
                        buffer: PROBE_DISPATCH_INDIRECT_HOST_BUFFER,
                        offset: 0,
                        size: probe_dispatch_indirect_host_buffer_desc().size,
                        after: None,
                    },
                )
            })
            .is_some();
        if encoded {
            self.dispatch_indirect = ReadbackState::Requested;
        }
        encoded
    }
    /// Encode one [`poll_readback`](crate::StreamWriter::poll_readback) for the
    /// indirect dispatch's readback and register its wait, unless it is already
    /// waiting or ready — [`poll_compute`](Self::poll_compute)'s protocol on this
    /// probe's handle.
    pub(super) fn poll_dispatch_indirect(&mut self) -> bool {
        if !self.dispatch_indirect.can_poll() {
            return false;
        }
        let Some(channel) = self.channel() else {
            return false;
        };
        let Some(sequence) =
            channel.encode_awaited(|stream| stream.poll_readback(PROBE_DISPATCH_INDIRECT_READBACK))
        else {
            return false;
        };
        self.dispatch_indirect = ReadbackState::Waiting { sequence };
        true
    }
    /// Drain, absorb, and report where the indirect dispatch's readback has got
    /// to.
    pub(super) fn dispatch_indirect_state(&mut self) -> u32 {
        if let Some(error) = self.drain() {
            self.dispatch_indirect = ReadbackState::Undecodable {
                reason: error.to_string(),
            };
            return DISPATCH_INDIRECT_UNDECODABLE;
        }
        match &self.dispatch_indirect {
            ReadbackState::Unasked => DISPATCH_INDIRECT_UNASKED,
            ReadbackState::Requested => DISPATCH_INDIRECT_REQUESTED,
            ReadbackState::Waiting { .. } => DISPATCH_INDIRECT_WAITING,
            ReadbackState::Pending => DISPATCH_INDIRECT_PENDING,
            ReadbackState::Ready { .. } => DISPATCH_INDIRECT_READY,
            ReadbackState::Failed { .. } => DISPATCH_INDIRECT_FAILED,
            ReadbackState::Undecodable { .. } => DISPATCH_INDIRECT_UNDECODABLE,
        }
    }
    /// The bytes the indirect dispatch's readback came back with, or an empty
    /// slice if it has not.
    pub(super) fn dispatch_indirect_bytes(&self) -> &[u8] {
        self.dispatch_indirect.bytes()
    }
}

pub(super) mod shim {
    use super::super::PROBE;
    use super::DISPATCH_INDIRECT_UNASKED;

    /// Ask the page to run a compute dispatch whose **workgroup counts come out
    /// of a buffer**, and start reading its tally back on the device it opened.
    ///
    /// `1` when the setup frame — the three buffers, the pipeline's four
    /// resources, the `write_buffer` that fills the args, an encoder, a compute
    /// pass that binds and dispatches indirectly, the copy, finish, submit and
    /// `request_readback` — is on the stream; `0` when no device has opened yet,
    /// the probe is re-entered, or another channel is installed.
    ///
    /// **This is the only observation of `dispatchWorkgroupsIndirect` in a real
    /// browser anywhere.** What comes back is a tally of which workgroup indices
    /// ran on each axis, so it says *which counts were used* and not merely that
    /// something was dispatched: a dispatch of
    /// [`PROBE_DISPATCH_INDIRECT_COUNTS`](super::PROBE_DISPATCH_INDIRECT_COUNTS)
    /// and a dispatch of `1×1×1` — what reading the decoy at the start of the
    /// args buffer would produce — read back differently.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_dispatch_indirect() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => u32::from(probe.request_dispatch_indirect()),
            Err(_) => 0,
        })
    }
    /// Poll the indirect dispatch's in-flight readback, once, on the reply
    /// channel.
    ///
    /// `1` when a [`poll_readback`](crate::StreamWriter::poll_readback) is on the
    /// stream with its wait registered; `0` when there is nothing to poll for. A
    /// no-op until the previous poll is answered, so the gate can call it blindly
    /// each frame.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_dispatch_indirect_poll() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => u32::from(probe.poll_dispatch_indirect()),
            Err(_) => 0,
        })
    }
    /// Drain the replies and report where the indirect dispatch's readback has
    /// got to — one of the `DISPATCH_INDIRECT_*` codes.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_dispatch_indirect_state() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => probe.dispatch_indirect_state(),
            Err(_) => super::DISPATCH_INDIRECT_UNASKED,
        })
    }
    /// Where the reason belonging to the last
    /// [`__crcbl_web_gpu_probe_dispatch_indirect_state`] starts — the browser's
    /// words under
    /// [`DISPATCH_INDIRECT_FAILED`](super::DISPATCH_INDIRECT_FAILED), the decode
    /// error under
    /// [`DISPATCH_INDIRECT_UNDECODABLE`](super::DISPATCH_INDIRECT_UNDECODABLE),
    /// and empty otherwise. Allocates nothing.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_dispatch_indirect_reason_ptr() -> *const u8 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => probe.dispatch_indirect.reason().as_ptr(),
            Err(_) => core::ptr::null(),
        })
    }
    /// How long that reason is, in UTF-8 bytes. Allocates nothing.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_dispatch_indirect_reason_len() -> u32 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => u32::try_from(probe.dispatch_indirect.reason().len()).unwrap_or(u32::MAX),
            Err(_) => 0,
        })
    }
    /// A pointer into wasm memory to the tally the indirect dispatch's readback
    /// came back with.
    ///
    /// Read [`__crcbl_web_gpu_probe_dispatch_indirect_bytes_len`] bytes from
    /// here, and only once
    /// [`__crcbl_web_gpu_probe_dispatch_indirect_state`] has answered
    /// [`DISPATCH_INDIRECT_READY`](super::DISPATCH_INDIRECT_READY): before that
    /// the length is `0` and this points at an empty buffer. Nothing here grows
    /// wasm memory, so the pointer is stable until the next drain.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_dispatch_indirect_bytes_ptr() -> *const u8 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => probe.dispatch_indirect_bytes().as_ptr(),
            Err(_) => core::ptr::null(),
        })
    }
    /// How many bytes [`__crcbl_web_gpu_probe_dispatch_indirect_bytes_ptr`]
    /// points at — the readback's length, or `0` if it has not answered.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_dispatch_indirect_bytes_len() -> u32 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => u32::try_from(probe.dispatch_indirect_bytes().len()).unwrap_or(u32::MAX),
            Err(_) => 0,
        })
    }
}

#[cfg(test)]
mod tests;
