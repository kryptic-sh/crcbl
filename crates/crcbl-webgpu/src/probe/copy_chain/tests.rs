use super::shim::{
    __crcbl_web_gpu_probe_copy_chain, __crcbl_web_gpu_probe_copy_chain_bytes_len,
    __crcbl_web_gpu_probe_copy_chain_bytes_ptr, __crcbl_web_gpu_probe_copy_chain_poll,
    __crcbl_web_gpu_probe_copy_chain_reason_len, __crcbl_web_gpu_probe_copy_chain_reason_ptr,
    __crcbl_web_gpu_probe_copy_chain_state,
};
use super::*;
use crate::probe::tests::{deliver, export_reason, open_device, take_frame};
use crate::probe::{PROBE, PROBE_DISPATCH_STORAGE_BUFFER, ReadbackState};
use crate::reply::Reply;
use crate::web::shim::__crcbl_web_gpu_stream_len;
use crate::{Command, ReplyWriter};

/// The copy-chain probe's bytes, read the way JS reads them.
fn copychain_bytes() -> Vec<u8> {
    let len = __crcbl_web_gpu_probe_copy_chain_bytes_len() as usize;
    let ptr = __crcbl_web_gpu_probe_copy_chain_bytes_ptr();
    if len == 0 {
        return Vec::new();
    }
    assert!(
        !ptr.is_null(),
        "the copy chain answered a length with no pointer"
    );
    // SAFETY: `ptr` and `len` are this thread's `Probe::copychain` bytes,
    // which nothing between the two calls above can have moved — neither
    // export allocates.
    let bytes = unsafe { core::slice::from_raw_parts(ptr, len) };
    bytes.to_vec()
}
/// **Every copy-chain handle is generation four**, a generation past every
/// other probe: the frame has two buffers, two textures, and the pipeline's
/// resources, a command buffer, a queue and a readback all live at once, and
/// none may land in the dispatch (`3 << 32`), draw (`2 << 32`) or readback
/// (`1 << 32`) probe's slot in the shared page. The two buffers and the two
/// textures each share a kind, so they differ by index within generation 4.
#[test]
fn the_copychain_handles_are_a_generation_past_every_other_probe() {
    for bits in [
        PROBE_COPY_CHAIN_STORAGE_BUFFER.to_bits(),
        PROBE_COPY_CHAIN_HOST_BUFFER.to_bits(),
        PROBE_COPY_CHAIN_IMAGE_A.to_bits(),
        PROBE_COPY_CHAIN_IMAGE_B.to_bits(),
        PROBE_COPY_CHAIN_SHADER_MODULE.to_bits(),
        PROBE_COPY_CHAIN_BIND_GROUP_LAYOUT.to_bits(),
        PROBE_COPY_CHAIN_BIND_GROUP.to_bits(),
        PROBE_COPY_CHAIN_PIPELINE_LAYOUT.to_bits(),
        PROBE_COPY_CHAIN_PIPELINE.to_bits(),
        PROBE_COPY_CHAIN_COMMAND_BUFFER.to_bits(),
        PROBE_COPY_CHAIN_QUEUE.to_bits(),
        PROBE_COPY_CHAIN_READBACK.to_bits(),
    ] {
        assert_eq!(bits >> 32, 4, "every copy-chain handle is generation four");
    }
    // The two buffers share a kind, so they must not share bits; likewise the
    // two textures.
    assert_ne!(
        PROBE_COPY_CHAIN_STORAGE_BUFFER.to_bits(),
        PROBE_COPY_CHAIN_HOST_BUFFER.to_bits()
    );
    assert_ne!(
        PROBE_COPY_CHAIN_IMAGE_A.to_bits(),
        PROBE_COPY_CHAIN_IMAGE_B.to_bits()
    );
    // A generation clear of the dispatch probe (`3 << 32`).
    assert_ne!(
        PROBE_COPY_CHAIN_STORAGE_BUFFER.to_bits(),
        PROBE_DISPATCH_STORAGE_BUFFER.to_bits()
    );
}
/// The copy-chain half: **one export, a whole frame** that dispatches red into
/// a storage buffer and moves it through two textures to a host buffer. The
/// three copies — buffer→image, image→image, image→buffer — are the point.
#[test]
fn the_copychain_export_encodes_the_dispatch_and_the_three_copies() {
    open_device();
    assert_eq!(__crcbl_web_gpu_probe_copy_chain(), 1);
    let commands = take_frame();
    let names: Vec<&str> = commands.iter().map(Command::name).collect();
    assert_eq!(
        names,
        vec![
            "CreateBuffer",
            "CreateBuffer",
            "CreateImage",
            "CreateImage",
            "CreateShaderModule",
            "CreateBindGroupLayout",
            "CreateBindGroup",
            "CreatePipelineLayout",
            "CreateComputePipeline",
            "CreateCommandEncoder",
            "BeginComputePass",
            "BindComputePipeline",
            "BindGroup",
            "Dispatch",
            "EndComputePass",
            "PipelineBarrier",
            "CopyBufferToImage",
            "CopyImageToImage",
            "CopyImageToBuffer",
            "Finish",
            "Submit",
            "RequestReadback",
        ],
        "the frame dispatches, barriers the storage buffer, then copies \
         buffer→image→image→buffer and reads back"
    );
    // The no-op barrier sits at the seam between the dispatch (ShaderWrite)
    // and the first copy (TransferSrc), carried whole though the replayer
    // records nothing.
    assert!(commands.contains(&Command::PipelineBarrier {
        buffers: vec![BufferBarrier {
            buffer: PROBE_COPY_CHAIN_STORAGE_BUFFER,
            from: ResourceState::ShaderWrite,
            to: ResourceState::TransferSrc,
            queue_transfer: None,
        }],
        images: Vec::new(),
        global: false,
    }));
    // The three copies, verbatim: the upload into the first texture, the
    // texture→texture copy, and the read-out into the host buffer.
    assert!(commands.contains(&Command::CopyBufferToImage {
        copy: probe_copychain_buffer_to_image(),
    }));
    assert!(commands.contains(&Command::CopyImageToImage {
        copy: probe_copychain_image_to_image(),
    }));
    assert!(commands.contains(&Command::Dispatch {
        x: PROBE_COPY_CHAIN_SIZE,
        y: 1,
        z: 1,
    }));
}
/// A copy-chain request before a device opens is refused and encodes nothing.
#[test]
fn a_copychain_request_before_a_device_opens_is_refused_and_encodes_nothing() {
    assert_eq!(__crcbl_web_gpu_probe_copy_chain(), 0);
    assert_eq!(__crcbl_web_gpu_stream_len(), 0);
    assert_eq!(__crcbl_web_gpu_probe_copy_chain_state(), COPY_CHAIN_UNASKED);
}
/// The whole copy-chain exchange through the exports alone: request, poll, and
/// a `ReadbackReady` carrying the red pattern for every texel, which reaches
/// the bytes exports. A `cargo test` has no `navigator.gpu`, so the replayer
/// is stood in for by a `ReplyWriter`.
#[test]
fn the_copychain_readback_reaches_the_bytes_exports_as_the_red_pattern() {
    open_device();
    assert_eq!(__crcbl_web_gpu_probe_copy_chain(), 1);
    let setup = take_frame();
    let poll_sequence = 2 + setup.len() as u64;
    assert_eq!(
        __crcbl_web_gpu_probe_copy_chain_state(),
        COPY_CHAIN_REQUESTED
    );

    assert_eq!(__crcbl_web_gpu_probe_copy_chain_poll(), 1);
    assert_eq!(__crcbl_web_gpu_probe_copy_chain_state(), COPY_CHAIN_WAITING);
    assert_eq!(
        take_frame(),
        vec![Command::PollReadback {
            readback: PROBE_COPY_CHAIN_READBACK,
        }]
    );

    let mut red = Vec::new();
    for _ in 0..PROBE_COPY_CHAIN_SLOTS {
        red.extend_from_slice(&PROBE_COPY_CHAIN_PATTERN_BYTES);
    }
    let mut replies = ReplyWriter::new();
    replies.readback_ready(poll_sequence, PROBE_COPY_CHAIN_READBACK, &red);
    deliver(replies.bytes());

    assert_eq!(__crcbl_web_gpu_probe_copy_chain_state(), COPY_CHAIN_READY);
    assert_eq!(copychain_bytes(), red);
    assert_eq!(&copychain_bytes()[..4], PROBE_COPY_CHAIN_PATTERN_BYTES);
    // Red is a value a zero-initialised texture cannot hold — the evidence the
    // gate reads back that both copies ran.
    assert_ne!(PROBE_COPY_CHAIN_PATTERN_BYTES, [0, 0, 0, 0]);
}
/// A `ReadbackFailed` naming the poll's sequence ends the copy chain probe in
/// `Failed` carrying the browser's words, instead of dropping it back to
/// `Pending` for the gate's deadline to diagnose as a timeout.
#[test]
fn a_readback_failure_for_the_copychain_poll_carries_its_reason_into_failed() {
    let mut probe = ReadbackState::Waiting { sequence: 7 };
    let advanced = probe.absorb(&[(
        7,
        Reply::ReadbackFailed {
            readback: PROBE_COPY_CHAIN_READBACK,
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
/// A `ReadbackFailed` naming **another** probe's sequence leaves the copy chain
/// probe waiting: one channel carries every probe's replies, so absorbing a
/// failure that is not its own would report the wrong probe as broken.
#[test]
fn a_copychain_probe_ignores_a_readback_failure_for_another_sequence() {
    let mut probe = ReadbackState::Waiting { sequence: 7 };
    let advanced = probe.absorb(&[(
        8,
        Reply::ReadbackFailed {
            readback: PROBE_COPY_CHAIN_READBACK,
            reason: "AbortError: Failed to execute 'mapAsync': the buffer was destroyed".to_owned(),
        },
    )]);
    assert!(!advanced);
    assert_eq!(probe, ReadbackState::Waiting { sequence: 7 });
}
/// A `ReadbackPending` for the poll's sequence still drops the copy chain probe
/// back to `Pending`, so the next frame polls again — the arm the failure
/// arm was added above.
#[test]
fn a_readback_pending_reply_drops_the_copychain_back_to_pending() {
    let mut probe = ReadbackState::Waiting { sequence: 7 };
    let advanced = probe.absorb(&[(
        7,
        Reply::ReadbackPending {
            readback: PROBE_COPY_CHAIN_READBACK,
        },
    )]);
    assert!(advanced);
    assert_eq!(probe, ReadbackState::Pending);
}
/// The copy chain probe's `Failed` reaches the ABI: the state export answers
/// [`COPY_CHAIN_FAILED`] and the reason exports carry the browser's own words.
#[test]
fn the_copychain_failure_reaches_the_state_and_reason_exports() {
    PROBE.with(|probe| {
        probe.borrow_mut().copychain = ReadbackState::Failed {
            reason: "AbortError: Failed to execute 'mapAsync': the buffer was destroyed".to_owned(),
        };
    });
    assert_eq!(__crcbl_web_gpu_probe_copy_chain_state(), COPY_CHAIN_FAILED);
    assert_eq!(
        export_reason(
            __crcbl_web_gpu_probe_copy_chain_reason_ptr,
            __crcbl_web_gpu_probe_copy_chain_reason_len,
        ),
        "AbortError: Failed to execute 'mapAsync': the buffer was destroyed"
    );
}
