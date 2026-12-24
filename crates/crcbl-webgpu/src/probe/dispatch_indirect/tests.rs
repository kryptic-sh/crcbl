use super::shim::{
    __crcbl_web_gpu_probe_dispatch_indirect, __crcbl_web_gpu_probe_dispatch_indirect_bytes_len,
    __crcbl_web_gpu_probe_dispatch_indirect_bytes_ptr,
    __crcbl_web_gpu_probe_dispatch_indirect_poll,
    __crcbl_web_gpu_probe_dispatch_indirect_reason_len,
    __crcbl_web_gpu_probe_dispatch_indirect_reason_ptr,
    __crcbl_web_gpu_probe_dispatch_indirect_state,
};
use super::*;
use crate::probe::shim::{__crcbl_web_gpu_probe_device, __crcbl_web_gpu_probe_device_state};
use crate::probe::tests::{
    deliver, export_reason, grant, granted, open_device, take_frame, waiting_replies,
};
use crate::probe::{
    DEVICE_WAITING, PROBE, PROBE_DISPATCH_PIPELINE, PROBE_DISPATCH_READBACK,
    PROBE_DISPATCH_STORAGE_BUFFER, ReadbackState,
};
use crate::reply::Reply;
use crate::web::shim::__crcbl_web_gpu_stream_len;
use crate::{Command, ReplyWriter};

/// The indirect dispatch probe's bytes, read the way JS reads them.
fn dispatch_indirect_bytes() -> Vec<u8> {
    let len = __crcbl_web_gpu_probe_dispatch_indirect_bytes_len() as usize;
    let ptr = __crcbl_web_gpu_probe_dispatch_indirect_bytes_ptr();
    if len == 0 {
        return Vec::new();
    }
    assert!(
        !ptr.is_null(),
        "the indirect dispatch answered a length with no pointer"
    );
    // SAFETY: `ptr` and `len` are this thread's `Probe::dispatch_indirect`
    // bytes, which nothing between the two calls above can have moved —
    // neither export allocates.
    let bytes = unsafe { core::slice::from_raw_parts(ptr, len) };
    bytes.to_vec()
}
/// One little-endian `u32` out of a byte array, for reading the args buffer
/// back the way the browser reads it.
fn le_u32(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().expect("four bytes"))
}
/// **Every indirect-dispatch handle is generation thirteen**, a generation
/// past every other probe: the frame has three buffers, the pipeline's four
/// resources, a command buffer, a queue and a readback all live at once, and
/// none of them may land in the slot another probe files its own resources
/// under in the shared page. The three buffers are the one case that shares a
/// type, so they differ by index within generation 13.
#[test]
fn the_indirect_dispatch_handles_are_a_generation_past_every_other_probe() {
    for bits in [
        PROBE_DISPATCH_INDIRECT_STORAGE_BUFFER.to_bits(),
        PROBE_DISPATCH_INDIRECT_HOST_BUFFER.to_bits(),
        PROBE_DISPATCH_INDIRECT_ARGS_BUFFER.to_bits(),
        PROBE_DISPATCH_INDIRECT_SHADER_MODULE.to_bits(),
        PROBE_DISPATCH_INDIRECT_BIND_GROUP_LAYOUT.to_bits(),
        PROBE_DISPATCH_INDIRECT_BIND_GROUP.to_bits(),
        PROBE_DISPATCH_INDIRECT_PIPELINE_LAYOUT.to_bits(),
        PROBE_DISPATCH_INDIRECT_PIPELINE.to_bits(),
        PROBE_DISPATCH_INDIRECT_COMMAND_BUFFER.to_bits(),
        PROBE_DISPATCH_INDIRECT_QUEUE.to_bits(),
        PROBE_DISPATCH_INDIRECT_READBACK.to_bits(),
    ] {
        assert_eq!(
            bits >> 32,
            13,
            "every indirect-dispatch handle is generation thirteen"
        );
    }
    // The three buffers share a kind, so no two of them may share bits.
    let buffers = [
        PROBE_DISPATCH_INDIRECT_STORAGE_BUFFER.to_bits(),
        PROBE_DISPATCH_INDIRECT_HOST_BUFFER.to_bits(),
        PROBE_DISPATCH_INDIRECT_ARGS_BUFFER.to_bits(),
    ];
    for (at, bits) in buffers.iter().enumerate() {
        assert!(
            !buffers[at + 1..].contains(bits),
            "two indirect-dispatch buffers share handle bits"
        );
    }
    // A generation clear of the direct dispatch probe, whose frame builds the
    // same kinds of resource.
    assert_ne!(
        PROBE_DISPATCH_INDIRECT_STORAGE_BUFFER.to_bits(),
        PROBE_DISPATCH_STORAGE_BUFFER.to_bits()
    );
    assert_ne!(
        PROBE_DISPATCH_INDIRECT_PIPELINE.to_bits(),
        PROBE_DISPATCH_PIPELINE.to_bits()
    );
    assert_ne!(
        PROBE_DISPATCH_INDIRECT_READBACK.to_bits(),
        PROBE_DISPATCH_READBACK.to_bits()
    );
}
/// **The tally regions fit inside the buffer the frame creates**, and the
/// counts fit inside their regions. Both are the layout's preconditions: a
/// region running past the buffer would put a workgroup's mark where WGSL's
/// bounds behaviour decides what happens, and a count past its region would
/// put it in the next axis's tally, where the gate would read it as that
/// axis's.
#[test]
fn the_workgroup_tally_regions_fit_inside_the_buffer_the_frame_creates() {
    assert_eq!(
        PROBE_DISPATCH_INDIRECT_BASES,
        [
            PROBE_DISPATCH_INDIRECT_TOTAL_SLOT + 1,
            PROBE_DISPATCH_INDIRECT_TOTAL_SLOT + 1 + PROBE_DISPATCH_INDIRECT_AXIS_SLOTS,
            PROBE_DISPATCH_INDIRECT_TOTAL_SLOT + 1 + PROBE_DISPATCH_INDIRECT_AXIS_SLOTS * 2,
        ],
        "the tally regions are the counter followed by one region per axis"
    );
    assert!(
        PROBE_DISPATCH_INDIRECT_BASES[2] + PROBE_DISPATCH_INDIRECT_AXIS_SLOTS
            <= PROBE_DISPATCH_INDIRECT_SLOTS,
        "the three tally regions and the counter run past the storage buffer"
    );
    for count in PROBE_DISPATCH_INDIRECT_COUNTS {
        assert!(
            count <= PROBE_DISPATCH_INDIRECT_AXIS_SLOTS,
            "workgroup count {count} does not fit in one tally region"
        );
    }
    assert_eq!(
        probe_dispatch_indirect_storage_buffer_desc().size,
        probe_dispatch_indirect_copy().size,
        "the copy carries the whole tally"
    );
}
/// **The args buffer says what the gate expects, at the offset the dispatch
/// names — and something else at the offset it does not.**
///
/// The decoy is the point: it is a legal `1, 1, 1` dispatch, so a replayer
/// that dropped the offset runs *successfully* and reads back a tally of one
/// workgroup. Without it, dropping the offset would read three zeros, and a
/// zero workgroup count is a validation error the browser would report — a
/// different failure, caught by different means, that says nothing about
/// whether the offset crossed.
#[test]
fn the_indirect_args_carry_the_counts_at_the_offset_the_dispatch_names() {
    let bytes = &PROBE_DISPATCH_INDIRECT_ARGS_BYTES;
    let at = PROBE_DISPATCH_INDIRECT_ARGS_OFFSET as usize;
    assert_eq!(
        [
            le_u32(bytes, at),
            le_u32(bytes, at + 4),
            le_u32(bytes, at + 8)
        ],
        PROBE_DISPATCH_INDIRECT_COUNTS,
        "the args at the dispatch's offset are the counts the gate checks for"
    );
    assert_eq!(
        [le_u32(bytes, 0), le_u32(bytes, 4), le_u32(bytes, 8)],
        [1, 1, 1],
        "the decoy at the buffer's start is the 1x1x1 a dropped offset would run"
    );
    assert_ne!(
        PROBE_DISPATCH_INDIRECT_COUNTS,
        [1, 1, 1],
        "counts of all ones would make the decoy indistinguishable from the real args"
    );
    assert_eq!(
        PROBE_DISPATCH_INDIRECT_ARGS_OFFSET % 4,
        0,
        "WebGPU requires dispatchWorkgroupsIndirect's offset to be a multiple of four"
    );
    assert!(
        at + 12 <= bytes.len(),
        "the three counts run past the end of the args buffer"
    );
}
/// **The shader marks the slots the layout constants name.** The WGSL is a
/// string, so nothing but this holds its indices to the constants the gate
/// reads the tally back with — and a mark landing one region over is a wrong
/// count read as a right one.
#[test]
fn the_indirect_dispatch_shader_marks_the_slots_the_layout_names() {
    for (name, expected) in [
        (
            "the counter",
            format!("atomicAdd(&out[{PROBE_DISPATCH_INDIRECT_TOTAL_SLOT}u], 1u)"),
        ),
        (
            "the x tally",
            format!("out[{}u + wid.x]", PROBE_DISPATCH_INDIRECT_BASES[0]),
        ),
        (
            "the y tally",
            format!("out[{}u + wid.y]", PROBE_DISPATCH_INDIRECT_BASES[1]),
        ),
        (
            "the z tally",
            format!("out[{}u + wid.z]", PROBE_DISPATCH_INDIRECT_BASES[2]),
        ),
        ("the mark", format!("{PROBE_DISPATCH_INDIRECT_MARK:#x}u")),
    ] {
        assert!(
            PROBE_DISPATCH_INDIRECT_WGSL.contains(&expected),
            "{name}: the shader does not write `{expected}`, so the tally it \
             leaves is not the one the gate reads"
        );
    }
    // One invocation per workgroup, so `workgroup_id` IS the grid the args
    // buffer asked for and the tally is a tally of workgroups.
    assert!(PROBE_DISPATCH_INDIRECT_WGSL.contains("@workgroup_size(1)"));
    assert!(PROBE_DISPATCH_INDIRECT_WGSL.contains("@builtin(workgroup_id)"));
    // Every workgroup sharing an axis index writes the same slot, so the
    // writes race and must be atomic whatever value they carry.
    assert!(PROBE_DISPATCH_INDIRECT_WGSL.contains("array<atomic<u32>>"));
    assert_eq!(
        PROBE_DISPATCH_INDIRECT_PIPELINE_DESC.workgroup_size,
        [1, 1, 1],
        "the descriptor's workgroup size disagrees with the module's"
    );
}
/// The indirect-dispatch half: **one export, a whole frame** that fills an
/// args buffer, dispatches off it and copies the tally out. The three buffers
/// and the pipeline's four resources come first, then the `WriteBuffer`, then
/// the encoder and a compute pass that binds the pipeline, binds the storage
/// group and records a `DispatchIndirect` before the buffer→buffer copy, the
/// finish, the submit and the `request_readback` the poll chases.
#[test]
fn the_dispatch_indirect_export_encodes_the_args_write_and_the_indirect_dispatch() {
    open_device();
    assert_eq!(__crcbl_web_gpu_probe_dispatch_indirect(), 1);
    let commands = take_frame();
    let names: Vec<&str> = commands.iter().map(Command::name).collect();
    assert_eq!(
        names,
        vec![
            "CreateBuffer",
            "CreateBuffer",
            "CreateBuffer",
            "CreateShaderModule",
            "CreateBindGroupLayout",
            "CreateBindGroup",
            "CreatePipelineLayout",
            "CreateComputePipeline",
            "WriteBuffer",
            "CreateCommandEncoder",
            "BeginComputePass",
            "BindComputePipeline",
            "BindGroup",
            "DispatchIndirect",
            "EndComputePass",
            "CopyBufferToBuffer",
            "Finish",
            "Submit",
            "RequestReadback",
        ],
        "the frame fills the args, then binds, dispatches indirectly and reads back"
    );
    // The args write goes out ahead of the encoder, so `queue.writeBuffer` is
    // ordered on the queue before the submit that reads the buffer.
    assert!(commands.contains(&Command::WriteBuffer {
        buffer: PROBE_DISPATCH_INDIRECT_ARGS_BUFFER,
        offset: 0,
        data: PROBE_DISPATCH_INDIRECT_ARGS_BYTES.to_vec(),
    }));
    // And the dispatch reads them at the offset the decoy sits before, which
    // is the whole reason the offset is not zero.
    assert!(commands.contains(&Command::DispatchIndirect {
        buffer: PROBE_DISPATCH_INDIRECT_ARGS_BUFFER,
        offset: PROBE_DISPATCH_INDIRECT_ARGS_OFFSET,
    }));
    // No direct dispatch anywhere in the frame: a `Dispatch` beside the
    // indirect one would write the tally whatever the buffer said.
    assert!(!names.contains(&"Dispatch"));
}
/// **Nothing waits on the setup frame**: every command in it is caller-
/// allocated and answered by nothing, so the wait belongs to the poll, not
/// here.
#[test]
fn the_dispatch_indirect_setup_frame_registers_no_wait_because_the_poll_is_awaited() {
    open_device();
    let before = waiting_replies();
    assert_eq!(__crcbl_web_gpu_probe_dispatch_indirect(), 1);
    assert_eq!(waiting_replies(), before);
    assert_eq!(
        __crcbl_web_gpu_probe_dispatch_indirect_state(),
        DISPATCH_INDIRECT_REQUESTED
    );
}
/// **A device has to have opened first**, the readback probe's ordering rule:
/// every command the frame carries is a device method.
#[test]
fn a_dispatch_indirect_request_before_a_device_opens_is_refused_and_encodes_nothing() {
    assert_eq!(__crcbl_web_gpu_probe_dispatch_indirect(), 0);
    assert_eq!(__crcbl_web_gpu_stream_len(), 0);
    assert_eq!(
        __crcbl_web_gpu_probe_dispatch_indirect_state(),
        DISPATCH_INDIRECT_UNASKED
    );

    grant(&granted("no device yet"));
    assert_eq!(__crcbl_web_gpu_probe_device(), 1);
    assert_eq!(__crcbl_web_gpu_probe_device_state(), DEVICE_WAITING);
    assert_eq!(__crcbl_web_gpu_probe_dispatch_indirect(), 0);
    assert_eq!(take_frame().len(), 1);
}
/// The whole indirect-dispatch exchange through the exports alone: request,
/// poll, and a `ReadbackReady` carrying the tally a correct dispatch leaves —
/// which reaches the bytes exports. This is the browser gate's path with the
/// replayer replaced by a `ReplyWriter`, as a `cargo test` has no
/// `navigator.gpu`.
#[test]
fn the_dispatch_indirect_readback_reaches_the_bytes_exports_as_the_workgroup_tally() {
    // `open_device` spends sequences 0 and 1, so the setup frame starts at 2
    // and the poll follows it — read the length off the frame rather than
    // hard-wiring it.
    open_device();
    assert_eq!(__crcbl_web_gpu_probe_dispatch_indirect(), 1);
    let setup = take_frame();
    let poll_sequence = 2 + setup.len() as u64;
    assert_eq!(
        __crcbl_web_gpu_probe_dispatch_indirect_state(),
        DISPATCH_INDIRECT_REQUESTED
    );

    assert_eq!(__crcbl_web_gpu_probe_dispatch_indirect_poll(), 1);
    assert_eq!(
        __crcbl_web_gpu_probe_dispatch_indirect_state(),
        DISPATCH_INDIRECT_WAITING
    );
    assert_eq!(
        take_frame(),
        vec![Command::PollReadback {
            readback: PROBE_DISPATCH_INDIRECT_READBACK,
        }]
    );

    // The tally the shader leaves when the browser dispatches the counts the
    // args named: the product in the counter, and one mark per index used on
    // each axis.
    let mut written = vec![0u8; (PROBE_DISPATCH_INDIRECT_SLOTS as usize) * 4];
    let workgroups: u32 = PROBE_DISPATCH_INDIRECT_COUNTS.iter().product();
    written[..4].copy_from_slice(&workgroups.to_le_bytes());
    for (axis, base) in PROBE_DISPATCH_INDIRECT_BASES.into_iter().enumerate() {
        for index in 0..PROBE_DISPATCH_INDIRECT_COUNTS[axis] {
            let at = ((base + index) as usize) * 4;
            written[at..at + 4].copy_from_slice(&PROBE_DISPATCH_INDIRECT_MARK_BYTES);
        }
    }
    let mut replies = ReplyWriter::new();
    replies.readback_ready(poll_sequence, PROBE_DISPATCH_INDIRECT_READBACK, &written);
    deliver(replies.bytes());

    assert_eq!(
        __crcbl_web_gpu_probe_dispatch_indirect_state(),
        DISPATCH_INDIRECT_READY
    );
    let bytes = dispatch_indirect_bytes();
    assert_eq!(bytes, written);
    // The three counts, read back out of the tally the way the gate reads
    // them: the last marked slot of each axis is that axis's count.
    for (axis, base) in PROBE_DISPATCH_INDIRECT_BASES.into_iter().enumerate() {
        let marked = (0..PROBE_DISPATCH_INDIRECT_AXIS_SLOTS)
            .filter(|index| {
                le_u32(&bytes, ((base + index) as usize) * 4) == PROBE_DISPATCH_INDIRECT_MARK
            })
            .count();
        assert_eq!(marked as u32, PROBE_DISPATCH_INDIRECT_COUNTS[axis]);
    }
    assert_eq!(le_u32(&bytes, 0), workgroups);
    // A mark is a value a zero-initialised buffer cannot hold — the whole
    // evidence the gate reads back from the browser.
    assert_ne!(PROBE_DISPATCH_INDIRECT_MARK_BYTES, [0, 0, 0, 0]);
}
/// A `ReadbackPending` for the poll's sequence drops the indirect dispatch
/// back to `Pending`, so the next frame polls again —
/// [`ReadbackState::absorb`]'s pending arm.
#[test]
fn a_readback_pending_reply_drops_the_indirect_dispatch_back_to_pending() {
    let mut probe = ReadbackState::Waiting { sequence: 7 };
    let advanced = probe.absorb(&[(
        7,
        Reply::ReadbackPending {
            readback: PROBE_DISPATCH_INDIRECT_READBACK,
        },
    )]);
    assert!(advanced);
    assert_eq!(probe, ReadbackState::Pending);
}
/// A `ReadbackReady` for the poll's sequence carries the bytes into `Ready`.
#[test]
fn a_readback_ready_reply_carries_the_indirect_dispatch_bytes_into_ready() {
    let mut probe = ReadbackState::Waiting { sequence: 7 };
    let bytes = PROBE_DISPATCH_INDIRECT_MARK_BYTES.to_vec();
    let advanced = probe.absorb(&[(
        7,
        Reply::ReadbackReady {
            readback: PROBE_DISPATCH_INDIRECT_READBACK,
            data: bytes.clone(),
        },
    )]);
    assert!(advanced);
    assert_eq!(probe, ReadbackState::Ready { bytes });
}
/// A reply for another sequence leaves the indirect dispatch waiting, exactly
/// as it leaves every other probe.
#[test]
fn an_indirect_dispatch_probe_ignores_a_reply_for_another_sequence() {
    let mut probe = ReadbackState::Waiting { sequence: 7 };
    let advanced = probe.absorb(&[(
        8,
        Reply::ReadbackReady {
            readback: PROBE_DISPATCH_INDIRECT_READBACK,
            data: vec![1, 2, 3, 4],
        },
    )]);
    assert!(!advanced);
    assert_eq!(probe, ReadbackState::Waiting { sequence: 7 });
}
/// A `ReadbackFailed` naming the poll's sequence ends the indirect dispatch
/// probe in `Failed` carrying the browser's words, instead of dropping it
/// back to `Pending` for the gate's deadline to diagnose as a timeout.
#[test]
fn a_readback_failure_for_the_indirect_dispatch_poll_carries_its_reason_into_failed() {
    let mut probe = ReadbackState::Waiting { sequence: 7 };
    let advanced = probe.absorb(&[(
        7,
        Reply::ReadbackFailed {
            readback: PROBE_DISPATCH_INDIRECT_READBACK,
            reason: "AbortError: Failed to execute 'mapAsync': the buffer was destroyed".to_owned(),
        },
    )]);
    assert!(advanced);
    assert_eq!(
        probe,
        ReadbackState::Failed {
            reason: "AbortError: Failed to execute 'mapAsync': the buffer was destroyed".to_owned(),
        }
    );
}
/// A `ReadbackFailed` naming **another** probe's sequence leaves the indirect
/// dispatch probe waiting: one channel carries every probe's replies, so
/// absorbing a failure that is not its own would report the wrong probe as
/// broken.
#[test]
fn an_indirect_dispatch_probe_ignores_a_readback_failure_for_another_sequence() {
    let mut probe = ReadbackState::Waiting { sequence: 7 };
    let advanced = probe.absorb(&[(
        8,
        Reply::ReadbackFailed {
            readback: PROBE_DISPATCH_INDIRECT_READBACK,
            reason: "AbortError: Failed to execute 'mapAsync': the buffer was destroyed".to_owned(),
        },
    )]);
    assert!(!advanced);
    assert_eq!(probe, ReadbackState::Waiting { sequence: 7 });
}
/// The indirect dispatch probe's `Failed` reaches the ABI: the state export
/// answers [`DISPATCH_INDIRECT_FAILED`] and the reason exports carry the
/// browser's own words.
#[test]
fn the_indirect_dispatch_failure_reaches_the_state_and_reason_exports() {
    PROBE.with(|probe| {
        probe.borrow_mut().dispatch_indirect = ReadbackState::Failed {
            reason: "AbortError: Failed to execute 'mapAsync': the buffer was destroyed".to_owned(),
        };
    });
    assert_eq!(
        __crcbl_web_gpu_probe_dispatch_indirect_state(),
        DISPATCH_INDIRECT_FAILED
    );
    assert_eq!(
        export_reason(
            __crcbl_web_gpu_probe_dispatch_indirect_reason_ptr,
            __crcbl_web_gpu_probe_dispatch_indirect_reason_len,
        ),
        "AbortError: Failed to execute 'mapAsync': the buffer was destroyed"
    );
}
