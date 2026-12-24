mod drift;

use crcbl_hal::{
    AdapterId, AdapterInfo, BackendKind, CompositeAlpha, DeviceCaps, DeviceType, Format,
    ImageAspect, Limits, PresentMode,
};

use super::shim::{
    __crcbl_web_gpu_probe_adapters, __crcbl_web_gpu_probe_bc_sample,
    __crcbl_web_gpu_probe_bc_sample_bytes_len, __crcbl_web_gpu_probe_bc_sample_bytes_ptr,
    __crcbl_web_gpu_probe_bc_sample_poll, __crcbl_web_gpu_probe_bc_sample_reason_len,
    __crcbl_web_gpu_probe_bc_sample_reason_ptr, __crcbl_web_gpu_probe_bc_sample_state,
    __crcbl_web_gpu_probe_bc_sample_supported, __crcbl_web_gpu_probe_clamp,
    __crcbl_web_gpu_probe_clamp_bytes_len, __crcbl_web_gpu_probe_clamp_bytes_ptr,
    __crcbl_web_gpu_probe_clamp_poll, __crcbl_web_gpu_probe_clamp_reason_len,
    __crcbl_web_gpu_probe_clamp_reason_ptr, __crcbl_web_gpu_probe_clamp_state,
    __crcbl_web_gpu_probe_clamp_supported, __crcbl_web_gpu_probe_compute,
    __crcbl_web_gpu_probe_compute_bytes_len, __crcbl_web_gpu_probe_compute_bytes_ptr,
    __crcbl_web_gpu_probe_compute_poll, __crcbl_web_gpu_probe_compute_reason_len,
    __crcbl_web_gpu_probe_compute_reason_ptr, __crcbl_web_gpu_probe_compute_state,
    __crcbl_web_gpu_probe_copychain, __crcbl_web_gpu_probe_copychain_bytes_len,
    __crcbl_web_gpu_probe_copychain_bytes_ptr, __crcbl_web_gpu_probe_copychain_poll,
    __crcbl_web_gpu_probe_copychain_reason_len, __crcbl_web_gpu_probe_copychain_reason_ptr,
    __crcbl_web_gpu_probe_copychain_state, __crcbl_web_gpu_probe_depth,
    __crcbl_web_gpu_probe_depth_bytes_len, __crcbl_web_gpu_probe_depth_bytes_ptr,
    __crcbl_web_gpu_probe_depth_poll, __crcbl_web_gpu_probe_depth_reason_len,
    __crcbl_web_gpu_probe_depth_reason_ptr, __crcbl_web_gpu_probe_depth_state,
    __crcbl_web_gpu_probe_device, __crcbl_web_gpu_probe_device_state,
    __crcbl_web_gpu_probe_dispatch_indirect, __crcbl_web_gpu_probe_dispatch_indirect_bytes_len,
    __crcbl_web_gpu_probe_dispatch_indirect_bytes_ptr,
    __crcbl_web_gpu_probe_dispatch_indirect_poll,
    __crcbl_web_gpu_probe_dispatch_indirect_reason_len,
    __crcbl_web_gpu_probe_dispatch_indirect_reason_ptr,
    __crcbl_web_gpu_probe_dispatch_indirect_state, __crcbl_web_gpu_probe_draw,
    __crcbl_web_gpu_probe_draw_bytes_len, __crcbl_web_gpu_probe_draw_bytes_ptr,
    __crcbl_web_gpu_probe_draw_poll, __crcbl_web_gpu_probe_draw_reason_len,
    __crcbl_web_gpu_probe_draw_reason_ptr, __crcbl_web_gpu_probe_draw_state,
    __crcbl_web_gpu_probe_fill, __crcbl_web_gpu_probe_fill_bytes_len,
    __crcbl_web_gpu_probe_fill_bytes_ptr, __crcbl_web_gpu_probe_fill_poll,
    __crcbl_web_gpu_probe_fill_reason_len, __crcbl_web_gpu_probe_fill_reason_ptr,
    __crcbl_web_gpu_probe_fill_state, __crcbl_web_gpu_probe_first_instance,
    __crcbl_web_gpu_probe_first_instance_bytes_len, __crcbl_web_gpu_probe_first_instance_bytes_ptr,
    __crcbl_web_gpu_probe_first_instance_poll, __crcbl_web_gpu_probe_first_instance_reason_len,
    __crcbl_web_gpu_probe_first_instance_reason_ptr, __crcbl_web_gpu_probe_first_instance_state,
    __crcbl_web_gpu_probe_first_instance_supported, __crcbl_web_gpu_probe_indirect,
    __crcbl_web_gpu_probe_indirect_bytes_len, __crcbl_web_gpu_probe_indirect_bytes_ptr,
    __crcbl_web_gpu_probe_indirect_poll, __crcbl_web_gpu_probe_indirect_reason_len,
    __crcbl_web_gpu_probe_indirect_reason_ptr, __crcbl_web_gpu_probe_indirect_state,
    __crcbl_web_gpu_probe_msaa, __crcbl_web_gpu_probe_msaa_bytes_len,
    __crcbl_web_gpu_probe_msaa_bytes_ptr, __crcbl_web_gpu_probe_msaa_poll,
    __crcbl_web_gpu_probe_msaa_reason_len, __crcbl_web_gpu_probe_msaa_reason_ptr,
    __crcbl_web_gpu_probe_msaa_samples, __crcbl_web_gpu_probe_msaa_state,
    __crcbl_web_gpu_probe_occlusion, __crcbl_web_gpu_probe_occlusion_bytes_len,
    __crcbl_web_gpu_probe_occlusion_bytes_ptr, __crcbl_web_gpu_probe_occlusion_poll,
    __crcbl_web_gpu_probe_occlusion_reason_len, __crcbl_web_gpu_probe_occlusion_reason_ptr,
    __crcbl_web_gpu_probe_occlusion_state, __crcbl_web_gpu_probe_occlusion_values_len,
    __crcbl_web_gpu_probe_occlusion_values_ptr, __crcbl_web_gpu_probe_occlusion_values_state,
    __crcbl_web_gpu_probe_parity, __crcbl_web_gpu_probe_parity_checked,
    __crcbl_web_gpu_probe_parity_failures_len, __crcbl_web_gpu_probe_parity_failures_ptr,
    __crcbl_web_gpu_probe_parity_held, __crcbl_web_gpu_probe_parity_report_len,
    __crcbl_web_gpu_probe_parity_report_ptr, __crcbl_web_gpu_probe_pass_span,
    __crcbl_web_gpu_probe_pass_span_len, __crcbl_web_gpu_probe_pass_span_ptr,
    __crcbl_web_gpu_probe_pass_span_state, __crcbl_web_gpu_probe_pass_span_supported,
    __crcbl_web_gpu_probe_present, __crcbl_web_gpu_probe_present_bytes_len,
    __crcbl_web_gpu_probe_present_bytes_ptr, __crcbl_web_gpu_probe_present_poll,
    __crcbl_web_gpu_probe_present_reason_len, __crcbl_web_gpu_probe_present_reason_ptr,
    __crcbl_web_gpu_probe_present_state, __crcbl_web_gpu_probe_readback_reason_len,
    __crcbl_web_gpu_probe_readback_reason_ptr, __crcbl_web_gpu_probe_readback_state,
    __crcbl_web_gpu_probe_reconfigure, __crcbl_web_gpu_probe_reconfigure_bytes_len,
    __crcbl_web_gpu_probe_reconfigure_bytes_ptr, __crcbl_web_gpu_probe_reconfigure_poll,
    __crcbl_web_gpu_probe_reconfigure_reason_len, __crcbl_web_gpu_probe_reconfigure_reason_ptr,
    __crcbl_web_gpu_probe_reconfigure_state, __crcbl_web_gpu_probe_state,
    __crcbl_web_gpu_probe_stencil, __crcbl_web_gpu_probe_stencil_bytes_len,
    __crcbl_web_gpu_probe_stencil_bytes_ptr, __crcbl_web_gpu_probe_stencil_poll,
    __crcbl_web_gpu_probe_stencil_reason_len, __crcbl_web_gpu_probe_stencil_reason_ptr,
    __crcbl_web_gpu_probe_stencil_state, __crcbl_web_gpu_probe_text_len,
    __crcbl_web_gpu_probe_text_ptr, __crcbl_web_gpu_probe_texture_sample,
    __crcbl_web_gpu_probe_texture_sample_bytes_len, __crcbl_web_gpu_probe_texture_sample_bytes_ptr,
    __crcbl_web_gpu_probe_texture_sample_poll, __crcbl_web_gpu_probe_texture_sample_reason_len,
    __crcbl_web_gpu_probe_texture_sample_reason_ptr, __crcbl_web_gpu_probe_texture_sample_state,
    __crcbl_web_gpu_probe_timestamp, __crcbl_web_gpu_probe_timestamp_len,
    __crcbl_web_gpu_probe_timestamp_ptr, __crcbl_web_gpu_probe_timestamp_state,
    __crcbl_web_gpu_probe_timestamp_supported,
};
use super::*;
use crate::web::shim::{
    __crcbl_web_gpu_reply_buffer, __crcbl_web_gpu_reply_commit, __crcbl_web_gpu_stream_len,
    __crcbl_web_gpu_stream_ptr, __crcbl_web_gpu_stream_release,
};
use crate::{Command, ReplyWriter, decode_stream, tag};

/// The text the last `state` call left, read the way JS reads it.
pub(in crate::probe) fn text() -> String {
    let len = __crcbl_web_gpu_probe_text_len() as usize;
    let ptr = __crcbl_web_gpu_probe_text_ptr();
    assert!(
        !ptr.is_null(),
        "the probe answered a length with no pointer"
    );
    // SAFETY: `ptr` and `len` are this thread's `Probe::text`, which nothing
    // between the two calls above can have moved — neither export allocates.
    let bytes = unsafe { core::slice::from_raw_parts(ptr, len) };
    String::from_utf8(bytes.to_vec()).expect("the probe's text is a Rust String")
}

/// Reads the frame out through the transport exports, as the shim does, and
/// returns what it decoded.
pub(in crate::probe) fn take_frame() -> Vec<Command> {
    let len = __crcbl_web_gpu_stream_len() as usize;
    assert!(len >= tag::HEADER_BYTES, "no channel is installed");
    let ptr = __crcbl_web_gpu_stream_ptr();
    // SAFETY: the pair the two calls above just handed out, and nothing
    // encodes between them.
    let bytes = unsafe { core::slice::from_raw_parts(ptr, len) };
    let commands = decode_stream(bytes).expect("the writer's own bytes decode");
    assert_eq!(__crcbl_web_gpu_stream_release(), 1);
    commands
}

/// Hands `bytes` to wasm the way `putReplyStream` does.
pub(in crate::probe) fn deliver(bytes: &[u8]) {
    let len = u32::try_from(bytes.len()).expect("a test buffer fits");
    let ptr = __crcbl_web_gpu_reply_buffer(len);
    assert!(!ptr.is_null(), "wasm would not take the replies");
    // SAFETY: `ptr` and `len` are what the call above just returned, and
    // nothing has called back into wasm since.
    unsafe { core::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, len as usize) };
    assert_eq!(__crcbl_web_gpu_reply_commit(len), 1);
}

/// An adapter, and its caps: a feature set spanning both halves of the
/// `u64` and a `max_image_2d` no default would produce, so the three
/// numeric exports cannot pass by reading zero or by swapping their halves.
pub(in crate::probe) fn granted(name: &str) -> (AdapterInfo, DeviceCaps) {
    let info = AdapterInfo {
        id: AdapterId(0),
        name: name.into(),
        vendor_id: 0,
        device_id: 0,
        device_type: DeviceType::Other,
        driver: String::new(),
        backend: BackendKind::WebGpu,
        luid: None,
    };
    let caps = DeviceCaps {
        // `COMPUTE` is bit 8, `RAY_QUERY` bit 24, `ACCELERATION_STRUCTURE`
        // bit 26 — all in the low word, which is why the corpus in
        // `tests/replies` carries the high-word case the enum cannot reach
        // yet.
        features: Features::COMPUTE | Features::RAY_QUERY,
        limits: Limits {
            max_image_2d: 16384,
            ..Limits::minimum()
        },
    };
    (info, caps)
}

/// The capabilities an opened device answers with — deliberately *less*
/// than [`granted`]'s adapter, which is what a WebGPU device is: the
/// features that were asked for, and the specification's default limits.
pub(in crate::probe) fn device_caps() -> DeviceCaps {
    DeviceCaps {
        features: Features::COMPUTE,
        limits: Limits {
            max_image_2d: 8192,
            ..Limits::minimum()
        },
    }
}

/// Enumerates, grants `adapter`, and leaves the probe with an adapter.
pub(in crate::probe) fn grant(adapter: &(AdapterInfo, DeviceCaps)) {
    assert_eq!(__crcbl_web_gpu_probe_adapters(), 1);
    assert_eq!(take_frame(), vec![Command::EnumerateAdapters]);
    let mut replies = ReplyWriter::new();
    replies.adapter(0, &adapter.0, &adapter.1);
    deliver(replies.bytes());
    assert_eq!(__crcbl_web_gpu_probe_state(), PROBE_GRANTED);
}

/// How many sequences the probe's own channel is still waiting on.
///
/// Reached through the thread-local rather than through an export, because
/// there is no export for it: what it is here to observe is a *negative* —
/// see the test below.
pub(in crate::probe) fn waiting_replies() -> usize {
    PROBE.with(|probe| {
        probe
            .borrow()
            .channel
            .as_ref()
            .map_or(0, |channel| channel.waiting_replies())
    })
}

/// Grants an adapter, opens a device, and leaves the probe with both.
///
/// What a buffer command needs on this side: `create_buffer` is a device
/// method, so the export refuses until the device request it made has been
/// answered.
pub(in crate::probe) fn open_device() {
    grant(&granted("has a device"));
    assert_eq!(__crcbl_web_gpu_probe_device(), 1);
    assert_eq!(take_frame().len(), 1);
    let mut replies = ReplyWriter::new();
    replies.device(1, &device_caps());
    deliver(replies.bytes());
    assert_eq!(__crcbl_web_gpu_probe_device_state(), DEVICE_OPENED);
}

/// The draw probe's bytes, read the way JS reads them.
fn draw_bytes() -> Vec<u8> {
    let len = __crcbl_web_gpu_probe_draw_bytes_len() as usize;
    let ptr = __crcbl_web_gpu_probe_draw_bytes_ptr();
    if len == 0 {
        return Vec::new();
    }
    assert!(!ptr.is_null(), "the draw answered a length with no pointer");
    // SAFETY: `ptr` and `len` are this thread's `Probe::draw` bytes, which
    // nothing between the two calls above can have moved — neither export
    // allocates.
    let bytes = unsafe { core::slice::from_raw_parts(ptr, len) };
    bytes.to_vec()
}

/// **Every draw handle is a generation past every other probe's**, which is
/// the whole point of `2 << 32`: the draw frame has an image, a view, a
/// buffer, a shader module, a pipeline layout, a pipeline, a command buffer, a
/// queue and a readback all live at once, and none of them may land in the
/// slot the readback or graphics-pipeline probe (both at `1 << 32`) files its
/// own resources under in the shared page.
#[test]
fn the_draw_handles_are_a_generation_past_every_other_probe() {
    for bits in [
        PROBE_DRAW_IMAGE.to_bits(),
        PROBE_DRAW_IMAGE_VIEW.to_bits(),
        PROBE_DRAW_BUFFER.to_bits(),
        PROBE_DRAW_SHADER_MODULE.to_bits(),
        PROBE_DRAW_PIPELINE_LAYOUT.to_bits(),
        PROBE_DRAW_PIPELINE.to_bits(),
        PROBE_DRAW_COMMAND_BUFFER.to_bits(),
        PROBE_DRAW_QUEUE.to_bits(),
        PROBE_DRAW_READBACK.to_bits(),
    ] {
        assert_eq!(bits, 2 << 32, "every draw handle is generation two");
    }
    // The graphics-pipeline probe (group R) and the readback probe (group S)
    // both sit at `1 << 32`, so the draw probe is one generation clear of both.
    assert_ne!(
        PROBE_DRAW_PIPELINE.to_bits(),
        PROBE_GRAPHICS_PIPELINE.to_bits()
    );
    assert_ne!(PROBE_DRAW_IMAGE.to_bits(), PROBE_IMAGE.to_bits());
    assert_ne!(PROBE_DRAW_READBACK.to_bits(), PROBE_READBACK.to_bits());
}

/// The draw half: **one export, a whole frame** that clears and then draws.
/// The pipeline's three resources come first, then the encoder and a render
/// pass that clears — and, unlike the readback probe's clear-only pass, binds
/// the pipeline and draws before the copy, the finish, the submit and the
/// `request_readback` that the poll will chase.
#[test]
fn the_draw_export_encodes_the_pipeline_the_clear_the_bind_and_the_draw() {
    open_device();
    assert_eq!(__crcbl_web_gpu_probe_draw(), 1);
    let commands = take_frame();
    let names: Vec<&str> = commands.iter().map(Command::name).collect();
    assert_eq!(
        names,
        vec![
            "CreateImage",
            "CreateImageView",
            "CreateBuffer",
            "CreateShaderModule",
            "CreatePipelineLayout",
            "CreateGraphicsPipeline",
            "CreateCommandEncoder",
            "BeginRenderPass",
            "BindGraphicsPipeline",
            "Draw",
            "EndRenderPass",
            "CopyImageToBuffer",
            "Finish",
            "Submit",
            "RequestReadback",
        ],
        "the frame builds the pipeline, then clears, binds, draws and reads back"
    );
    // The two commands the draw arms add inside the pass, verbatim: the bind
    // names the draw pipeline, and the draw is three vertices of one instance
    // — the fullscreen triangle.
    assert!(commands.contains(&Command::BindGraphicsPipeline {
        pipeline: PROBE_DRAW_PIPELINE,
    }));
    assert!(commands.contains(&Command::Draw {
        vertices: 0..3,
        instances: 0..1,
    }));
}

/// **Nothing waits on the setup frame**: every command in it is caller-
/// allocated and answered by nothing, so the wait belongs to the poll, not
/// here — a registered wait would hold a slot for a reply never coming.
#[test]
fn the_draw_setup_frame_registers_no_wait_because_the_poll_is_what_is_awaited() {
    open_device();
    let before = waiting_replies();
    assert_eq!(__crcbl_web_gpu_probe_draw(), 1);
    assert_eq!(waiting_replies(), before);
    assert_eq!(__crcbl_web_gpu_probe_draw_state(), DRAW_REQUESTED);
}

/// **A device has to have opened first**, the readback probe's ordering rule:
/// every command the frame carries is a device method.
#[test]
fn a_draw_request_before_a_device_opens_is_refused_and_encodes_nothing() {
    assert_eq!(__crcbl_web_gpu_probe_draw(), 0);
    assert_eq!(__crcbl_web_gpu_stream_len(), 0);
    assert_eq!(__crcbl_web_gpu_probe_draw_state(), DRAW_UNASKED);

    grant(&granted("no device yet"));
    assert_eq!(__crcbl_web_gpu_probe_device(), 1);
    assert_eq!(__crcbl_web_gpu_probe_device_state(), DEVICE_WAITING);
    assert_eq!(__crcbl_web_gpu_probe_draw(), 0);
    assert_eq!(take_frame().len(), 1);
}

/// The whole draw exchange through the exports alone: request, poll, and a
/// `ReadbackReady` carrying the drawn pixels — which reach the bytes exports
/// as the draw colour. This is the browser gate's path with the replayer
/// replaced by a `ReplyWriter`, as a `cargo test` has no `navigator.gpu`.
#[test]
fn the_draw_readback_reaches_the_bytes_exports_as_the_drawn_colour() {
    // `open_device` spends sequences 0 (the adapter) and 1 (the device), so
    // the setup frame starts at 2 and the poll that follows it is the command
    // after the frame's own — read the length off the frame rather than
    // hard-wiring it so a later command added to the frame does not silently
    // point the reply at the wrong sequence.
    open_device();
    assert_eq!(__crcbl_web_gpu_probe_draw(), 1);
    let setup = take_frame();
    let poll_sequence = 2 + setup.len() as u64;
    assert_eq!(__crcbl_web_gpu_probe_draw_state(), DRAW_REQUESTED);

    assert_eq!(__crcbl_web_gpu_probe_draw_poll(), 1);
    assert_eq!(__crcbl_web_gpu_probe_draw_state(), DRAW_WAITING);
    assert_eq!(
        take_frame(),
        vec![Command::PollReadback {
            readback: PROBE_DRAW_READBACK,
        }]
    );

    let mut drawn = Vec::new();
    for _ in 0..(PROBE_READBACK_SIZE * PROBE_READBACK_SIZE) {
        drawn.extend_from_slice(&PROBE_DRAW_COLOR_BYTES);
    }
    let mut replies = ReplyWriter::new();
    replies.readback_ready(poll_sequence, PROBE_DRAW_READBACK, &drawn);
    deliver(replies.bytes());

    assert_eq!(__crcbl_web_gpu_probe_draw_state(), DRAW_READY);
    assert_eq!(draw_bytes(), drawn);
    assert_eq!(&draw_bytes()[..4], PROBE_DRAW_COLOR_BYTES);
    // The draw colour is not the clear's byte form the pass loaded with —
    // the whole evidence the gate reads back from the browser. The draw
    // probe's clear shares the readback probe's channels, so its bytes are
    // `PROBE_READBACK_CLEAR_BYTES`.
    assert_ne!(PROBE_DRAW_COLOR_BYTES, PROBE_READBACK_CLEAR_BYTES);
}

/// A `ReadbackPending` for the poll's sequence drops the draw back to
/// `Pending`, so the next frame polls again — [`ReadbackState::absorb`]'s pending
/// arm, tested at the enum because the sequence is known there.
#[test]
fn a_readback_pending_reply_drops_the_draw_back_to_pending() {
    let mut draw = ReadbackState::Waiting { sequence: 7 };
    let advanced = draw.absorb(&[(
        7,
        Reply::ReadbackPending {
            readback: PROBE_DRAW_READBACK,
        },
    )]);
    assert!(advanced);
    assert_eq!(draw, ReadbackState::Pending);
}

/// A `ReadbackReady` for the poll's sequence carries the bytes into `Ready`.
#[test]
fn a_readback_ready_reply_carries_the_draw_bytes_into_ready() {
    let mut draw = ReadbackState::Waiting { sequence: 7 };
    let bytes = vec![255, 0, 0, 255];
    let advanced = draw.absorb(&[(
        7,
        Reply::ReadbackReady {
            readback: PROBE_DRAW_READBACK,
            data: bytes.clone(),
        },
    )]);
    assert!(advanced);
    assert_eq!(draw, ReadbackState::Ready { bytes });
}

/// A reply for another sequence leaves the draw waiting, exactly as it leaves
/// every other probe: one channel carries every probe's replies, and each
/// takes only its own.
#[test]
fn a_draw_probe_ignores_a_reply_for_another_sequence() {
    let mut draw = ReadbackState::Waiting { sequence: 7 };
    let advanced = draw.absorb(&[(
        8,
        Reply::ReadbackReady {
            readback: PROBE_DRAW_READBACK,
            data: vec![1, 2, 3, 4],
        },
    )]);
    assert!(!advanced);
    assert_eq!(draw, ReadbackState::Waiting { sequence: 7 });
}

/// The indirect probe's bytes, read the way JS reads them —
/// [`draw_bytes`]'s indirect sibling.
fn indirect_bytes() -> Vec<u8> {
    let len = __crcbl_web_gpu_probe_indirect_bytes_len() as usize;
    let ptr = __crcbl_web_gpu_probe_indirect_bytes_ptr();
    if len == 0 {
        return Vec::new();
    }
    assert!(
        !ptr.is_null(),
        "the indirect probe answered a length with no pointer"
    );
    // SAFETY: `ptr` and `len` are this thread's `Probe::indirect` bytes, which
    // nothing between the two calls above can have moved — neither export
    // allocates.
    let bytes = unsafe { core::slice::from_raw_parts(ptr, len) };
    bytes.to_vec()
}

/// **Every indirect handle is a generation past every other probe's** — the
/// point of `7 << 32`: the indirect frame has an image, a view, three buffers,
/// a shader module, a pipeline layout, a pipeline, a command buffer, a queue
/// and a readback live at once, and none may land in another probe's slot in
/// the shared page. The three buffers share the generation but not the index.
#[test]
fn the_indirect_handles_are_a_generation_past_every_other_probe() {
    for bits in [
        PROBE_INDIRECT_IMAGE.to_bits(),
        PROBE_INDIRECT_IMAGE_VIEW.to_bits(),
        PROBE_INDIRECT_BUFFER.to_bits(),
        PROBE_INDIRECT_ARGS_BUFFER.to_bits(),
        PROBE_INDIRECT_INDEX_BUFFER.to_bits(),
        PROBE_INDIRECT_SHADER_MODULE.to_bits(),
        PROBE_INDIRECT_PIPELINE_LAYOUT.to_bits(),
        PROBE_INDIRECT_PIPELINE.to_bits(),
        PROBE_INDIRECT_COMMAND_BUFFER.to_bits(),
        PROBE_INDIRECT_QUEUE.to_bits(),
        PROBE_INDIRECT_READBACK.to_bits(),
    ] {
        assert_eq!(bits >> 32, 7, "every indirect handle is generation seven");
    }
    // The three buffers are distinct by index within the shared generation.
    assert_ne!(
        PROBE_INDIRECT_BUFFER.to_bits(),
        PROBE_INDIRECT_ARGS_BUFFER.to_bits()
    );
    assert_ne!(
        PROBE_INDIRECT_ARGS_BUFFER.to_bits(),
        PROBE_INDIRECT_INDEX_BUFFER.to_bits()
    );
    // And a generation clear of the draw probe it mirrors.
    assert_ne!(PROBE_INDIRECT_IMAGE.to_bits(), PROBE_DRAW_IMAGE.to_bits());
    assert_ne!(
        PROBE_INDIRECT_READBACK.to_bits(),
        PROBE_DRAW_READBACK.to_bits()
    );
}

/// The indirect half: **one export, a whole frame** that fills the args and
/// index buffers with `WriteBuffer`, then clears, binds the pipeline and index
/// buffer, and records a `DrawIndexedIndirect` — the draw probe's frame with
/// the draw made indirect. The two writes land before the encoder so
/// `queue.writeBuffer` is ordered ahead of the submit that reads them.
#[test]
fn the_indirect_export_encodes_the_writes_the_bind_and_the_indirect_draw() {
    open_device();
    assert_eq!(__crcbl_web_gpu_probe_indirect(), 1);
    let commands = take_frame();
    let names: Vec<&str> = commands.iter().map(Command::name).collect();
    assert_eq!(
        names,
        vec![
            "CreateImage",
            "CreateImageView",
            "CreateBuffer",
            "CreateBuffer",
            "CreateBuffer",
            "CreateShaderModule",
            "CreatePipelineLayout",
            "CreateGraphicsPipeline",
            "WriteBuffer",
            "WriteBuffer",
            "CreateCommandEncoder",
            "BeginRenderPass",
            "BindGraphicsPipeline",
            "BindIndexBuffer",
            "DrawIndexedIndirect",
            "EndRenderPass",
            "CopyImageToBuffer",
            "Finish",
            "Submit",
            "RequestReadback",
        ],
        "the frame builds the pipeline, fills the buffers, binds and draws indirect, then reads back"
    );
    // The args write carries the padded pair and its decoy, and the indirect
    // draw reads them from offset 0 at the padded stride.
    assert!(commands.contains(&Command::WriteBuffer {
        buffer: PROBE_INDIRECT_ARGS_BUFFER,
        offset: 0,
        data: PROBE_INDIRECT_ARGS_BYTES.to_vec(),
    }));
    assert!(commands.contains(&Command::DrawIndexedIndirect {
        buffer: PROBE_INDIRECT_ARGS_BUFFER,
        offset: 0,
        draw_count: PROBE_INDIRECT_DRAWS,
        stride: PROBE_INDIRECT_STRIDE,
    }));
}

/// **The args buffer is laid out so that a replayer which ignored the stride
/// cannot leave the draw colour** — which is the whole of what the browser
/// gate's indirect group holds
/// `Capability::IndirectArgumentPaddedStride`'s `Support::Yes` to, asserted
/// here on the bytes rather than trusted from a comment.
///
/// Three offsets and one rule: the structure at 0 and the decoy one *tight*
/// stride in have `indexCount == 0`, and only the structure at
/// [`PROBE_INDIRECT_STRIDE`] has the fullscreen triangle's three indices. A
/// walk at the tight stride, a draw count of one, or no draw at all
/// therefore all leave the clear.
///
/// **What turns it red.** The stride shrinking to the tight one, so the
/// padded and decoy structures become the same words; the drawing structure
/// moving to offset 0, which a tight walk would reach too; the decoy growing
/// a draw, which would make a tight walk pass; or the buffer no longer
/// covering the last offset the walk lands on, which WebGPU refuses rather
/// than draws.
#[test]
fn only_the_structure_at_the_padded_stride_draws_the_triangle() {
    let index_count = |at: u32| -> u32 {
        let at = at as usize;
        u32::from_le_bytes(
            PROBE_INDIRECT_ARGS_BYTES[at..at + 4]
                .try_into()
                .expect("four bytes of an argument structure"),
        )
    };

    // Both constants are literals, so this one settles before the test runs
    // — which is the earliest a stride that stopped being padded can be
    // caught, and clippy asks for it in this form rather than as an
    // assertion nothing can fail at runtime.
    const {
        assert!(
            PROBE_INDIRECT_STRIDE > PROBE_INDIRECT_TIGHT_STRIDE,
            "the stride the draw walks at must be wider than the structure, or nothing about \
             it is padded"
        );
    }
    assert_eq!(
        PROBE_INDIRECT_STRIDE % 4,
        0,
        "every offset the walk lands on is an indirectOffset, which WebGPU requires to be a \
         multiple of four"
    );
    assert_eq!(
        PROBE_INDIRECT_ARGS_BYTES.len() as u32,
        PROBE_INDIRECT_STRIDE * (PROBE_INDIRECT_DRAWS - 1) + PROBE_INDIRECT_TIGHT_STRIDE,
        "the buffer must cover the last structure the padded walk reads and no more, or the \
         browser refuses the draw instead of making it"
    );

    assert_eq!(
        index_count(0),
        0,
        "the first structure must draw nothing, or the picture is the same whatever the \
         stride was"
    );
    assert_eq!(
        index_count(PROBE_INDIRECT_TIGHT_STRIDE),
        0,
        "the decoy a tightly packed walk lands on must draw nothing, or that walk leaves the \
         draw colour too and the gate cannot tell the two apart"
    );
    assert_eq!(
        index_count(PROBE_INDIRECT_STRIDE),
        3,
        "the structure at the padded stride is the only one that draws, and it draws the \
         fullscreen triangle's three indices"
    );
}

/// **A device has to have opened first**, the draw probe's ordering rule:
/// every command the frame carries is a device method.
#[test]
fn an_indirect_request_before_a_device_opens_is_refused_and_encodes_nothing() {
    assert_eq!(__crcbl_web_gpu_probe_indirect(), 0);
    assert_eq!(__crcbl_web_gpu_stream_len(), 0);
    assert_eq!(__crcbl_web_gpu_probe_indirect_state(), INDIRECT_UNASKED);
}

/// The whole indirect exchange through the exports alone: request, poll, and a
/// `ReadbackReady` carrying the drawn pixels — which reach the bytes exports as
/// the draw colour, proving the indirect draw put exactly what a direct draw
/// would. The browser gate's path with the replayer replaced by a
/// `ReplyWriter`, as a `cargo test` has no `navigator.gpu`.
#[test]
fn the_indirect_readback_reaches_the_bytes_exports_as_the_drawn_colour() {
    open_device();
    assert_eq!(__crcbl_web_gpu_probe_indirect(), 1);
    let setup = take_frame();
    let poll_sequence = 2 + setup.len() as u64;
    assert_eq!(__crcbl_web_gpu_probe_indirect_state(), INDIRECT_REQUESTED);

    assert_eq!(__crcbl_web_gpu_probe_indirect_poll(), 1);
    assert_eq!(__crcbl_web_gpu_probe_indirect_state(), INDIRECT_WAITING);
    assert_eq!(
        take_frame(),
        vec![Command::PollReadback {
            readback: PROBE_INDIRECT_READBACK,
        }]
    );

    let mut drawn = Vec::new();
    for _ in 0..(PROBE_READBACK_SIZE * PROBE_READBACK_SIZE) {
        drawn.extend_from_slice(&PROBE_INDIRECT_COLOR_BYTES);
    }
    let mut replies = ReplyWriter::new();
    replies.readback_ready(poll_sequence, PROBE_INDIRECT_READBACK, &drawn);
    deliver(replies.bytes());

    assert_eq!(__crcbl_web_gpu_probe_indirect_state(), INDIRECT_READY);
    assert_eq!(indirect_bytes(), drawn);
    assert_eq!(&indirect_bytes()[..4], PROBE_INDIRECT_COLOR_BYTES);
    // The draw colour is not the clear the pass loaded with — the whole
    // evidence the gate reads back from the browser.
    assert_ne!(PROBE_INDIRECT_COLOR_BYTES, PROBE_READBACK_CLEAR_BYTES);
}

/// A `ReadbackPending` for the poll's sequence drops the indirect probe back
/// to `Pending`, so the next frame polls again — [`ReadbackState::absorb`]'s
/// pending arm.
#[test]
fn a_readback_pending_reply_drops_the_indirect_probe_back_to_pending() {
    let mut indirect = ReadbackState::Waiting { sequence: 7 };
    let advanced = indirect.absorb(&[(
        7,
        Reply::ReadbackPending {
            readback: PROBE_INDIRECT_READBACK,
        },
    )]);
    assert!(advanced);
    assert_eq!(indirect, ReadbackState::Pending);
}

/// A `ReadbackReady` for the poll's sequence carries the bytes into `Ready`.
#[test]
fn a_readback_ready_reply_carries_the_indirect_bytes_into_ready() {
    let mut indirect = ReadbackState::Waiting { sequence: 7 };
    let bytes = vec![255, 0, 0, 255];
    let advanced = indirect.absorb(&[(
        7,
        Reply::ReadbackReady {
            readback: PROBE_INDIRECT_READBACK,
            data: bytes.clone(),
        },
    )]);
    assert!(advanced);
    assert_eq!(indirect, ReadbackState::Ready { bytes });
}

/// The present probe's bytes, read the way JS reads them.
fn present_bytes() -> Vec<u8> {
    let len = __crcbl_web_gpu_probe_present_bytes_len() as usize;
    let ptr = __crcbl_web_gpu_probe_present_bytes_ptr();
    if len == 0 {
        return Vec::new();
    }
    assert!(
        !ptr.is_null(),
        "the present answered a length with no pointer"
    );
    // SAFETY: `ptr` and `len` are this thread's `Probe::present` bytes, which
    // nothing between the two calls above can have moved — neither export
    // allocates.
    let bytes = unsafe { core::slice::from_raw_parts(ptr, len) };
    bytes.to_vec()
}

/// **Every present handle is a generation past every other probe's**, which is
/// the whole point of `5 << 32`: the present frame has a surface, a swapchain,
/// an image, a view, a buffer, a command buffer, a queue and a readback all
/// live at once, and none of them may land in the slot the copy-chain or fill
/// probe (both at `4 << 32`) files its own resources under in the shared page.
#[test]
fn the_present_handles_are_a_generation_past_every_other_probe() {
    for bits in [
        PROBE_PRESENT_SURFACE.to_bits(),
        PROBE_PRESENT_SWAPCHAIN.to_bits(),
        PROBE_PRESENT_IMAGE.to_bits(),
        PROBE_PRESENT_VIEW.to_bits(),
        PROBE_PRESENT_BUFFER.to_bits(),
        PROBE_PRESENT_COMMAND_BUFFER.to_bits(),
        PROBE_PRESENT_QUEUE.to_bits(),
        PROBE_PRESENT_READBACK.to_bits(),
    ] {
        assert_eq!(bits >> 32, 5, "every present handle is generation five");
    }
    // A generation clear of the copy-chain and fill probes (both `4 << 32`),
    // and of every earlier probe below that.
    assert_ne!(PROBE_PRESENT_IMAGE.to_bits(), PROBE_DRAW_IMAGE.to_bits());
    assert_ne!(
        PROBE_PRESENT_READBACK.to_bits(),
        PROBE_FILL_READBACK.to_bits()
    );
    assert_ne!(PROBE_PRESENT_SURFACE.to_bits(), PROBE_SURFACE.to_bits());
}

/// The present half: **one export, a whole frame** that creates a surface,
/// configures a swapchain on it, acquires the frame, clears the *acquired*
/// view, copies it out, submits, presents (a no-op) and reads back — the first
/// probe to drive a real canvas context. The copy is recorded before the
/// present, which is what makes the acquired frame observable.
#[test]
fn the_present_export_encodes_the_surface_swapchain_acquire_clear_and_present() {
    open_device();
    assert_eq!(__crcbl_web_gpu_probe_present(7), 1);
    let commands = take_frame();
    let names: Vec<&str> = commands.iter().map(Command::name).collect();
    assert_eq!(
        names,
        vec![
            "CreateSurface",
            "CreateSwapchain",
            "AcquireNextFrame",
            "CreateBuffer",
            "CreateCommandEncoder",
            "BeginRenderPass",
            "EndRenderPass",
            "CopyImageToBuffer",
            "Finish",
            "Submit",
            "Present",
            "RequestReadback",
        ],
        "the frame configures a canvas, acquires, clears, copies, submits, presents and reads back"
    );
    // The acquire binds the present probe's own image and view under the
    // swapchain, and the present names that swapchain with no waits — the
    // no-op the browser composites on rAF.
    assert!(commands.contains(&Command::AcquireNextFrame {
        swapchain: PROBE_PRESENT_SWAPCHAIN,
        image: PROBE_PRESENT_IMAGE,
        view: PROBE_PRESENT_VIEW,
    }));
    assert!(commands.contains(&Command::Present {
        swapchain: PROBE_PRESENT_SWAPCHAIN,
        waits: Vec::new(),
        present_id: None,
    }));
}

/// **The present probe asks for an sRGB swapchain and expects the encoded
/// bytes**, which is the whole of what lets group X see a canvas presenting
/// unencoded frames.
///
/// Both halves are load-bearing and both are checked against the transfer
/// function rather than against themselves: a linear swapchain reads the clear
/// colour straight back, and expected bytes that drifted onto the unencoded
/// ones would pass on exactly the build that shipped a whole transfer function
/// too dark. The third assertion is the one that keeps the *colour* honest —
/// `0.0` and `1.0` are fixed points of the encode, so a probe clearing to red
/// cannot tell the two targets apart in any channel.
#[test]
fn the_present_probe_asks_for_an_srgb_swapchain_and_expects_encoded_bytes() {
    assert!(
        probe_present_swapchain_desc().format.is_srgb(),
        "a linear swapchain reads the clear colour back unchanged and proves nothing",
    );
    for channel in 0..3 {
        let linear = PROBE_PRESENT_COLOR[channel];
        // The sRGB transfer function, above its linear toe — every component
        // here is well past `0.0031308`.
        let encoded = 1.055 * linear.powf(1.0 / 2.4) - 0.055;
        assert_eq!(
            PROBE_PRESENT_COLOR_BYTES[channel],
            byte_of(encoded),
            "channel {channel} of PROBE_PRESENT_COLOR_BYTES is not the sRGB encode of {linear}",
        );
        assert_eq!(
            PROBE_PRESENT_UNENCODED_BYTES[channel],
            byte_of(linear),
            "channel {channel} of PROBE_PRESENT_UNENCODED_BYTES is not {linear} unencoded",
        );
        let apart =
            PROBE_PRESENT_COLOR_BYTES[channel].abs_diff(PROBE_PRESENT_UNENCODED_BYTES[channel]);
        assert!(
            apart > PROBE_PRESENT_COLOR_TOLERANCE * 2,
            "channel {channel} moves only {apart} levels under the encode, which the \
             gate's tolerance of {PROBE_PRESENT_COLOR_TOLERANCE} cannot separate",
        );
    }
    // Alpha is never encoded, so it is the one component the two agree on.
    assert_eq!(
        PROBE_PRESENT_COLOR_BYTES[3],
        PROBE_PRESENT_UNENCODED_BYTES[3]
    );
}

/// A unorm component as the byte it is stored in, for the check above.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the argument is clamped into 0..=255 on the line before the cast"
)]
fn byte_of(value: f32) -> u8 {
    (value * 255.0).round().clamp(0.0, 255.0) as u8
}

/// **Nothing waits on the setup frame**: every command in it is caller-
/// allocated and answered by nothing — the present included, being a no-op —
/// so the wait belongs to the poll, not here.
#[test]
fn the_present_setup_frame_registers_no_wait_because_the_poll_is_what_is_awaited() {
    open_device();
    let before = waiting_replies();
    assert_eq!(__crcbl_web_gpu_probe_present(7), 1);
    assert_eq!(waiting_replies(), before);
    assert_eq!(__crcbl_web_gpu_probe_present_state(), PRESENT_REQUESTED);
}

/// **A device has to have opened first**, the draw probe's ordering rule:
/// every command after the surface is a device method.
#[test]
fn a_present_request_before_a_device_opens_is_refused_and_encodes_nothing() {
    assert_eq!(__crcbl_web_gpu_probe_present(7), 0);
    assert_eq!(__crcbl_web_gpu_stream_len(), 0);
    assert_eq!(__crcbl_web_gpu_probe_present_state(), PRESENT_UNASKED);

    grant(&granted("no device yet"));
    assert_eq!(__crcbl_web_gpu_probe_device(), 1);
    assert_eq!(__crcbl_web_gpu_probe_device_state(), DEVICE_WAITING);
    assert_eq!(__crcbl_web_gpu_probe_present(7), 0);
    assert_eq!(take_frame().len(), 1);
}

/// The whole present exchange through the exports alone: request, poll, and a
/// `ReadbackReady` carrying the presented pixels — which reach the bytes
/// exports as the present colour. The browser gate's path with the replayer
/// replaced by a `ReplyWriter`, as a `cargo test` has no `navigator.gpu`.
#[test]
fn the_present_readback_reaches_the_bytes_exports_as_the_present_colour() {
    // `open_device` spends sequences 0 (the adapter) and 1 (the device), so
    // the setup frame starts at 2 and the poll that follows it is the command
    // after the frame's own — read the length off the frame rather than
    // hard-wiring it.
    open_device();
    assert_eq!(__crcbl_web_gpu_probe_present(7), 1);
    let setup = take_frame();
    let poll_sequence = 2 + setup.len() as u64;
    assert_eq!(__crcbl_web_gpu_probe_present_state(), PRESENT_REQUESTED);

    assert_eq!(__crcbl_web_gpu_probe_present_poll(), 1);
    assert_eq!(__crcbl_web_gpu_probe_present_state(), PRESENT_WAITING);
    assert_eq!(
        take_frame(),
        vec![Command::PollReadback {
            readback: PROBE_PRESENT_READBACK,
        }]
    );

    let mut presented = Vec::new();
    for _ in 0..(PROBE_READBACK_SIZE * PROBE_READBACK_SIZE) {
        presented.extend_from_slice(&PROBE_PRESENT_COLOR_BYTES);
    }
    let mut replies = ReplyWriter::new();
    replies.readback_ready(poll_sequence, PROBE_PRESENT_READBACK, &presented);
    deliver(replies.bytes());

    assert_eq!(__crcbl_web_gpu_probe_present_state(), PRESENT_READY);
    assert_eq!(present_bytes(), presented);
    assert_eq!(&present_bytes()[..4], PROBE_PRESENT_COLOR_BYTES);
}

/// A `ReadbackPending` for the poll's sequence drops the present back to
/// `Pending`, so the next frame polls again — [`ReadbackState::absorb`]'s
/// pending arm, tested at the enum because the sequence is known there.
#[test]
fn a_readback_pending_reply_drops_the_present_back_to_pending() {
    let mut present = ReadbackState::Waiting { sequence: 7 };
    let advanced = present.absorb(&[(
        7,
        Reply::ReadbackPending {
            readback: PROBE_PRESENT_READBACK,
        },
    )]);
    assert!(advanced);
    assert_eq!(present, ReadbackState::Pending);
}

/// A `ReadbackReady` for the poll's sequence carries the bytes into `Ready`.
#[test]
fn a_readback_ready_reply_carries_the_present_bytes_into_ready() {
    let mut present = ReadbackState::Waiting { sequence: 7 };
    let bytes = vec![255, 0, 0, 255];
    let advanced = present.absorb(&[(
        7,
        Reply::ReadbackReady {
            readback: PROBE_PRESENT_READBACK,
            data: bytes.clone(),
        },
    )]);
    assert!(advanced);
    assert_eq!(present, ReadbackState::Ready { bytes });
}

/// A reply for another sequence leaves the present waiting, exactly as it
/// leaves every other probe: one channel carries every probe's replies, and
/// each takes only its own.
#[test]
fn a_present_probe_ignores_a_reply_for_another_sequence() {
    let mut present = ReadbackState::Waiting { sequence: 7 };
    let advanced = present.absorb(&[(
        8,
        Reply::ReadbackReady {
            readback: PROBE_PRESENT_READBACK,
            data: vec![1, 2, 3, 4],
        },
    )]);
    assert!(!advanced);
    assert_eq!(present, ReadbackState::Waiting { sequence: 7 });
}

/// The reconfigure probe's bytes, read the way JS reads them.
fn reconfigure_bytes() -> Vec<u8> {
    let len = __crcbl_web_gpu_probe_reconfigure_bytes_len() as usize;
    let ptr = __crcbl_web_gpu_probe_reconfigure_bytes_ptr();
    if len == 0 {
        return Vec::new();
    }
    assert!(
        !ptr.is_null(),
        "the reconfigure answered a length with no pointer"
    );
    // SAFETY: `ptr` and `len` are this thread's `Probe::reconfig` bytes, which
    // nothing between the two calls above can have moved — neither export
    // allocates.
    let bytes = unsafe { core::slice::from_raw_parts(ptr, len) };
    bytes.to_vec()
}

/// **Every reconfigure handle is a generation past the present probe's** — the
/// whole point of `6 << 32`: the two probes can both run in the shared page
/// without one's live resource landing in the other's slot.
#[test]
fn the_reconfigure_handles_are_a_generation_past_the_present_probe() {
    for bits in [
        PROBE_RECONFIG_SURFACE.to_bits(),
        PROBE_RECONFIG_SWAPCHAIN.to_bits(),
        PROBE_RECONFIG_IMAGE.to_bits(),
        PROBE_RECONFIG_VIEW.to_bits(),
        PROBE_RECONFIG_BUFFER.to_bits(),
        PROBE_RECONFIG_COMMAND_BUFFER.to_bits(),
        PROBE_RECONFIG_QUEUE.to_bits(),
        PROBE_RECONFIG_READBACK.to_bits(),
    ] {
        assert_eq!(bits >> 32, 6, "every reconfigure handle is generation six");
    }
    assert_ne!(
        PROBE_RECONFIG_IMAGE.to_bits(),
        PROBE_PRESENT_IMAGE.to_bits()
    );
    assert_ne!(
        PROBE_RECONFIG_READBACK.to_bits(),
        PROBE_PRESENT_READBACK.to_bits()
    );
}

/// The reconfigure half: **one export, a whole frame** that creates a surface,
/// configures a swapchain `Rgba8Unorm`, RECONFIGURES it `Bgra8Unorm`, acquires
/// the frame, clears it, copies it out, submits, presents and reads back. The
/// reconfigure is the command the present frame does not have.
#[test]
fn the_reconfigure_export_encodes_the_create_reconfigure_acquire_and_present() {
    open_device();
    assert_eq!(__crcbl_web_gpu_probe_reconfigure(7), 1);
    let commands = take_frame();
    let names: Vec<&str> = commands.iter().map(Command::name).collect();
    assert_eq!(
        names,
        vec![
            "CreateSurface",
            "CreateSwapchain",
            "ReconfigureSwapchain",
            "AcquireNextFrame",
            "CreateBuffer",
            "CreateCommandEncoder",
            "BeginRenderPass",
            "EndRenderPass",
            "CopyImageToBuffer",
            "Finish",
            "Submit",
            "Present",
            "RequestReadback",
        ],
        "the frame creates, reconfigures, acquires, clears, copies, submits, presents and reads back"
    );
    // The swapchain is created `Rgba8Unorm` and then reconfigured `Bgra8Unorm`
    // — the format change that is the whole observable — on the same handle.
    assert!(commands.contains(&Command::CreateSwapchain {
        swapchain: PROBE_RECONFIG_SWAPCHAIN,
        label: Some("crcbl-webgpu reconfigure swapchain".into()),
        surface: PROBE_RECONFIG_SURFACE,
        format: Format::Rgba8Unorm,
        extent: (PROBE_READBACK_SIZE, PROBE_READBACK_SIZE),
        image_count: 2,
        present_mode: PresentMode::Fifo,
        composite_alpha: CompositeAlpha::Opaque,
    }));
    assert!(commands.contains(&Command::ReconfigureSwapchain {
        swapchain: PROBE_RECONFIG_SWAPCHAIN,
        label: Some("crcbl-webgpu reconfigure swapchain".into()),
        surface: PROBE_RECONFIG_SURFACE,
        format: Format::Bgra8Unorm,
        extent: (PROBE_READBACK_SIZE, PROBE_READBACK_SIZE),
        image_count: 2,
        present_mode: PresentMode::Fifo,
        composite_alpha: CompositeAlpha::Opaque,
    }));
}

/// **A device has to have opened first**, the present probe's ordering rule:
/// every command after the surface is a device method.
#[test]
fn a_reconfigure_request_before_a_device_opens_is_refused_and_encodes_nothing() {
    assert_eq!(__crcbl_web_gpu_probe_reconfigure(7), 0);
    assert_eq!(__crcbl_web_gpu_stream_len(), 0);
    assert_eq!(__crcbl_web_gpu_probe_reconfigure_state(), RECONFIG_UNASKED);

    grant(&granted("no device yet"));
    assert_eq!(__crcbl_web_gpu_probe_device(), 1);
    assert_eq!(__crcbl_web_gpu_probe_device_state(), DEVICE_WAITING);
    assert_eq!(__crcbl_web_gpu_probe_reconfigure(7), 0);
    assert_eq!(take_frame().len(), 1);
}

/// The whole reconfigure exchange through the exports alone: request, poll, and
/// a `ReadbackReady` carrying the reconfigured pixels — which reach the bytes
/// exports as the BGRA present colour, `[0, 0, 255, 255]`, not RGBA's
/// `[255, 0, 0, 255]`. That byte order is the proof the reconfigure ran.
#[test]
fn the_reconfigure_readback_reaches_the_bytes_exports_as_the_bgra_present_colour() {
    // `open_device` spends sequences 0 and 1, so the setup frame starts at 2
    // and its poll is the command after the frame's own — read the length off
    // the frame rather than hard-wiring it.
    open_device();
    assert_eq!(__crcbl_web_gpu_probe_reconfigure(7), 1);
    let setup = take_frame();
    let poll_sequence = 2 + setup.len() as u64;
    assert_eq!(
        __crcbl_web_gpu_probe_reconfigure_state(),
        RECONFIG_REQUESTED
    );

    assert_eq!(__crcbl_web_gpu_probe_reconfigure_poll(), 1);
    assert_eq!(__crcbl_web_gpu_probe_reconfigure_state(), RECONFIG_WAITING);
    assert_eq!(
        take_frame(),
        vec![Command::PollReadback {
            readback: PROBE_RECONFIG_READBACK,
        }]
    );

    let mut reconfigured = Vec::new();
    for _ in 0..(PROBE_READBACK_SIZE * PROBE_READBACK_SIZE) {
        reconfigured.extend_from_slice(&PROBE_RECONFIG_COLOR_BYTES);
    }
    let mut replies = ReplyWriter::new();
    replies.readback_ready(poll_sequence, PROBE_RECONFIG_READBACK, &reconfigured);
    deliver(replies.bytes());

    assert_eq!(__crcbl_web_gpu_probe_reconfigure_state(), RECONFIG_READY);
    assert_eq!(reconfigure_bytes(), reconfigured);
    assert_eq!(&reconfigure_bytes()[..4], PROBE_RECONFIG_COLOR_BYTES);
    // And it is the BGRA red, not RGBA's — a stub that skipped the reconfigure
    // would have left the swapchain `Rgba8Unorm` and answered this instead.
    // Spelled out rather than named: this probe's colour has one RGBA
    // spelling, and it is not the present probe's, which is a mid-tone.
    assert_ne!(&reconfigure_bytes()[..4], [255, 0, 0, 255]);
}

/// A `ReadbackPending` for the poll's sequence drops the reconfigure back to
/// `Pending`, so the next frame polls again — [`ReadbackState::absorb`]'s
/// pending arm, tested at the enum because the sequence is known there.
#[test]
fn a_readback_pending_reply_drops_the_reconfigure_back_to_pending() {
    let mut reconfig = ReadbackState::Waiting { sequence: 7 };
    let advanced = reconfig.absorb(&[(
        7,
        Reply::ReadbackPending {
            readback: PROBE_RECONFIG_READBACK,
        },
    )]);
    assert!(advanced);
    assert_eq!(reconfig, ReadbackState::Pending);
}

/// A `ReadbackReady` for the poll's sequence carries the bytes into `Ready`.
#[test]
fn a_readback_ready_reply_carries_the_reconfigure_bytes_into_ready() {
    let mut reconfig = ReadbackState::Waiting { sequence: 7 };
    let bytes = vec![0, 0, 255, 255];
    let advanced = reconfig.absorb(&[(
        7,
        Reply::ReadbackReady {
            readback: PROBE_RECONFIG_READBACK,
            data: bytes.clone(),
        },
    )]);
    assert!(advanced);
    assert_eq!(reconfig, ReadbackState::Ready { bytes });
}

/// A reply for another sequence leaves the reconfigure waiting, exactly as it
/// leaves every other probe.
#[test]
fn a_reconfigure_probe_ignores_a_reply_for_another_sequence() {
    let mut reconfig = ReadbackState::Waiting { sequence: 7 };
    let advanced = reconfig.absorb(&[(
        8,
        Reply::ReadbackReady {
            readback: PROBE_RECONFIG_READBACK,
            data: vec![1, 2, 3, 4],
        },
    )]);
    assert!(!advanced);
    assert_eq!(reconfig, ReadbackState::Waiting { sequence: 7 });
}

/// The dispatch probe's bytes, read the way JS reads them.
fn compute_bytes() -> Vec<u8> {
    let len = __crcbl_web_gpu_probe_compute_bytes_len() as usize;
    let ptr = __crcbl_web_gpu_probe_compute_bytes_ptr();
    if len == 0 {
        return Vec::new();
    }
    assert!(
        !ptr.is_null(),
        "the dispatch answered a length with no pointer"
    );
    // SAFETY: `ptr` and `len` are this thread's `Probe::compute` bytes, which
    // nothing between the two calls above can have moved — neither export
    // allocates.
    let bytes = unsafe { core::slice::from_raw_parts(ptr, len) };
    bytes.to_vec()
}

/// **Every dispatch handle is a generation past every other probe's**, which
/// is the whole point of `3 << 32`: the dispatch frame has two buffers, a
/// shader, a bind-group layout, a bind group, a pipeline layout, a pipeline, a
/// command buffer, a queue and a readback all live at once, and none of them
/// may land in the slot the readback (`1 << 32`) or draw (`2 << 32`) probe
/// files its own resources under in the shared page. The two buffers are the
/// one case that shares a type, so they differ by index within generation 3.
#[test]
fn the_dispatch_handles_are_a_generation_past_every_other_probe() {
    for bits in [
        PROBE_DISPATCH_STORAGE_BUFFER.to_bits(),
        PROBE_DISPATCH_HOST_BUFFER.to_bits(),
        PROBE_DISPATCH_SHADER_MODULE.to_bits(),
        PROBE_DISPATCH_BIND_GROUP_LAYOUT.to_bits(),
        PROBE_DISPATCH_BIND_GROUP.to_bits(),
        PROBE_DISPATCH_PIPELINE_LAYOUT.to_bits(),
        PROBE_DISPATCH_PIPELINE.to_bits(),
        PROBE_DISPATCH_COMMAND_BUFFER.to_bits(),
        PROBE_DISPATCH_QUEUE.to_bits(),
        PROBE_DISPATCH_READBACK.to_bits(),
    ] {
        assert_eq!(bits >> 32, 3, "every dispatch handle is generation three");
    }
    // The two buffers share a kind, so they must not share bits.
    assert_ne!(
        PROBE_DISPATCH_STORAGE_BUFFER.to_bits(),
        PROBE_DISPATCH_HOST_BUFFER.to_bits()
    );
    // A generation clear of both the readback probe (`1 << 32`) and the draw
    // probe (`2 << 32`).
    assert_ne!(
        PROBE_DISPATCH_STORAGE_BUFFER.to_bits(),
        PROBE_DRAW_BUFFER.to_bits()
    );
    assert_ne!(
        PROBE_DISPATCH_PIPELINE.to_bits(),
        PROBE_COMPUTE_PIPELINE.to_bits()
    );
    assert_ne!(
        PROBE_DISPATCH_READBACK.to_bits(),
        PROBE_DRAW_READBACK.to_bits()
    );
}

/// The dispatch half: **one export, a whole frame** that dispatches into a
/// storage buffer and copies it out. The two buffers and the pipeline's four
/// resources come first, then the encoder and a compute pass that binds the
/// pipeline, binds the storage group and dispatches before the buffer→buffer
/// copy, the finish, the submit and the `request_readback` the poll chases.
#[test]
fn the_compute_export_encodes_the_pipeline_the_bind_and_the_dispatch() {
    open_device();
    assert_eq!(__crcbl_web_gpu_probe_compute(), 1);
    let commands = take_frame();
    let names: Vec<&str> = commands.iter().map(Command::name).collect();
    assert_eq!(
        names,
        vec![
            "CreateBuffer",
            "CreateBuffer",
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
            "CopyBufferToBuffer",
            "Finish",
            "Submit",
            "RequestReadback",
        ],
        "the frame builds the pipeline, then binds, dispatches and reads back"
    );
    // The three commands the dispatch arms add inside the pass, verbatim: the
    // pipeline bind names the dispatch pipeline, the group binds the storage
    // buffer at slot 0 with no dynamic offsets, and the dispatch is one
    // workgroup in each dimension.
    assert!(commands.contains(&Command::BindComputePipeline {
        pipeline: PROBE_DISPATCH_PIPELINE,
    }));
    assert!(commands.contains(&Command::BindGroup {
        slot: 0,
        group: PROBE_DISPATCH_BIND_GROUP,
        dynamic_offsets: Vec::new(),
        layout: PROBE_DISPATCH_PIPELINE_LAYOUT,
    }));
    assert!(commands.contains(&Command::Dispatch { x: 1, y: 1, z: 1 }));
}

/// **Nothing waits on the setup frame**: every command in it is caller-
/// allocated and answered by nothing, so the wait belongs to the poll, not
/// here — [`the_draw_setup_frame_registers_no_wait_because_the_poll_is_what_is_awaited`]'s
/// rule on the dispatch's frame.
#[test]
fn the_compute_setup_frame_registers_no_wait_because_the_poll_is_what_is_awaited() {
    open_device();
    let before = waiting_replies();
    assert_eq!(__crcbl_web_gpu_probe_compute(), 1);
    assert_eq!(waiting_replies(), before);
    assert_eq!(__crcbl_web_gpu_probe_compute_state(), COMPUTE_REQUESTED);
}

/// **A device has to have opened first**, the readback probe's ordering rule:
/// every command the frame carries is a device method.
#[test]
fn a_compute_request_before_a_device_opens_is_refused_and_encodes_nothing() {
    assert_eq!(__crcbl_web_gpu_probe_compute(), 0);
    assert_eq!(__crcbl_web_gpu_stream_len(), 0);
    assert_eq!(__crcbl_web_gpu_probe_compute_state(), COMPUTE_UNASKED);

    grant(&granted("no device yet"));
    assert_eq!(__crcbl_web_gpu_probe_device(), 1);
    assert_eq!(__crcbl_web_gpu_probe_device_state(), DEVICE_WAITING);
    assert_eq!(__crcbl_web_gpu_probe_compute(), 0);
    assert_eq!(take_frame().len(), 1);
}

/// The whole dispatch exchange through the exports alone: request, poll, and a
/// `ReadbackReady` carrying the dispatched pattern — which reaches the bytes
/// exports. This is the browser gate's path with the replayer replaced by a
/// `ReplyWriter`, as a `cargo test` has no `navigator.gpu`.
#[test]
fn the_compute_readback_reaches_the_bytes_exports_as_the_dispatch_pattern() {
    // `open_device` spends sequences 0 and 1, so the setup frame starts at 2
    // and the poll follows it — read the length off the frame rather than
    // hard-wiring it, so a later command added to the frame does not point the
    // reply at the wrong sequence.
    open_device();
    assert_eq!(__crcbl_web_gpu_probe_compute(), 1);
    let setup = take_frame();
    let poll_sequence = 2 + setup.len() as u64;
    assert_eq!(__crcbl_web_gpu_probe_compute_state(), COMPUTE_REQUESTED);

    assert_eq!(__crcbl_web_gpu_probe_compute_poll(), 1);
    assert_eq!(__crcbl_web_gpu_probe_compute_state(), COMPUTE_WAITING);
    assert_eq!(
        take_frame(),
        vec![Command::PollReadback {
            readback: PROBE_DISPATCH_READBACK,
        }]
    );

    let mut written = Vec::new();
    for _ in 0..PROBE_DISPATCH_SLOTS {
        written.extend_from_slice(&PROBE_DISPATCH_PATTERN_BYTES);
    }
    let mut replies = ReplyWriter::new();
    replies.readback_ready(poll_sequence, PROBE_DISPATCH_READBACK, &written);
    deliver(replies.bytes());

    assert_eq!(__crcbl_web_gpu_probe_compute_state(), COMPUTE_READY);
    assert_eq!(compute_bytes(), written);
    assert_eq!(&compute_bytes()[..4], PROBE_DISPATCH_PATTERN_BYTES);
    // The pattern is a value a zero-initialised buffer cannot hold — the whole
    // evidence the gate reads back from the browser.
    assert_ne!(PROBE_DISPATCH_PATTERN_BYTES, [0, 0, 0, 0]);
}

/// A `ReadbackPending` for the poll's sequence drops the dispatch back to
/// `Pending`, so the next frame polls again — [`ReadbackState::absorb`]'s
/// pending arm.
#[test]
fn a_readback_pending_reply_drops_the_dispatch_back_to_pending() {
    let mut compute = ReadbackState::Waiting { sequence: 7 };
    let advanced = compute.absorb(&[(
        7,
        Reply::ReadbackPending {
            readback: PROBE_DISPATCH_READBACK,
        },
    )]);
    assert!(advanced);
    assert_eq!(compute, ReadbackState::Pending);
}

/// A `ReadbackReady` for the poll's sequence carries the bytes into `Ready`.
#[test]
fn a_readback_ready_reply_carries_the_dispatch_bytes_into_ready() {
    let mut compute = ReadbackState::Waiting { sequence: 7 };
    let bytes = vec![0xEF, 0xBE, 0xAD, 0xDE];
    let advanced = compute.absorb(&[(
        7,
        Reply::ReadbackReady {
            readback: PROBE_DISPATCH_READBACK,
            data: bytes.clone(),
        },
    )]);
    assert!(advanced);
    assert_eq!(compute, ReadbackState::Ready { bytes });
}

/// A reply for another sequence leaves the dispatch waiting, exactly as it
/// leaves every other probe.
#[test]
fn a_compute_probe_ignores_a_reply_for_another_sequence() {
    let mut compute = ReadbackState::Waiting { sequence: 7 };
    let advanced = compute.absorb(&[(
        8,
        Reply::ReadbackReady {
            readback: PROBE_DISPATCH_READBACK,
            data: vec![1, 2, 3, 4],
        },
    )]);
    assert!(!advanced);
    assert_eq!(compute, ReadbackState::Waiting { sequence: 7 });
}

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

/// The copy-chain probe's bytes, read the way JS reads them.
fn copychain_bytes() -> Vec<u8> {
    let len = __crcbl_web_gpu_probe_copychain_bytes_len() as usize;
    let ptr = __crcbl_web_gpu_probe_copychain_bytes_ptr();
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
        PROBE_COPYCHAIN_STORAGE_BUFFER.to_bits(),
        PROBE_COPYCHAIN_HOST_BUFFER.to_bits(),
        PROBE_COPYCHAIN_IMAGE_A.to_bits(),
        PROBE_COPYCHAIN_IMAGE_B.to_bits(),
        PROBE_COPYCHAIN_SHADER_MODULE.to_bits(),
        PROBE_COPYCHAIN_BIND_GROUP_LAYOUT.to_bits(),
        PROBE_COPYCHAIN_BIND_GROUP.to_bits(),
        PROBE_COPYCHAIN_PIPELINE_LAYOUT.to_bits(),
        PROBE_COPYCHAIN_PIPELINE.to_bits(),
        PROBE_COPYCHAIN_COMMAND_BUFFER.to_bits(),
        PROBE_COPYCHAIN_QUEUE.to_bits(),
        PROBE_COPYCHAIN_READBACK.to_bits(),
    ] {
        assert_eq!(bits >> 32, 4, "every copy-chain handle is generation four");
    }
    // The two buffers share a kind, so they must not share bits; likewise the
    // two textures.
    assert_ne!(
        PROBE_COPYCHAIN_STORAGE_BUFFER.to_bits(),
        PROBE_COPYCHAIN_HOST_BUFFER.to_bits()
    );
    assert_ne!(
        PROBE_COPYCHAIN_IMAGE_A.to_bits(),
        PROBE_COPYCHAIN_IMAGE_B.to_bits()
    );
    // A generation clear of the dispatch probe (`3 << 32`).
    assert_ne!(
        PROBE_COPYCHAIN_STORAGE_BUFFER.to_bits(),
        PROBE_DISPATCH_STORAGE_BUFFER.to_bits()
    );
}

/// The copy-chain half: **one export, a whole frame** that dispatches red into
/// a storage buffer and moves it through two textures to a host buffer. The
/// three copies — buffer→image, image→image, image→buffer — are the point.
#[test]
fn the_copychain_export_encodes_the_dispatch_and_the_three_copies() {
    open_device();
    assert_eq!(__crcbl_web_gpu_probe_copychain(), 1);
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
            buffer: PROBE_COPYCHAIN_STORAGE_BUFFER,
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
        x: PROBE_COPYCHAIN_SIZE,
        y: 1,
        z: 1,
    }));
}

/// A copy-chain request before a device opens is refused and encodes nothing.
#[test]
fn a_copychain_request_before_a_device_opens_is_refused_and_encodes_nothing() {
    assert_eq!(__crcbl_web_gpu_probe_copychain(), 0);
    assert_eq!(__crcbl_web_gpu_stream_len(), 0);
    assert_eq!(__crcbl_web_gpu_probe_copychain_state(), COPYCHAIN_UNASKED);
}

/// The whole copy-chain exchange through the exports alone: request, poll, and
/// a `ReadbackReady` carrying the red pattern for every texel, which reaches
/// the bytes exports. A `cargo test` has no `navigator.gpu`, so the replayer
/// is stood in for by a `ReplyWriter`.
#[test]
fn the_copychain_readback_reaches_the_bytes_exports_as_the_red_pattern() {
    open_device();
    assert_eq!(__crcbl_web_gpu_probe_copychain(), 1);
    let setup = take_frame();
    let poll_sequence = 2 + setup.len() as u64;
    assert_eq!(__crcbl_web_gpu_probe_copychain_state(), COPYCHAIN_REQUESTED);

    assert_eq!(__crcbl_web_gpu_probe_copychain_poll(), 1);
    assert_eq!(__crcbl_web_gpu_probe_copychain_state(), COPYCHAIN_WAITING);
    assert_eq!(
        take_frame(),
        vec![Command::PollReadback {
            readback: PROBE_COPYCHAIN_READBACK,
        }]
    );

    let mut red = Vec::new();
    for _ in 0..PROBE_COPYCHAIN_SLOTS {
        red.extend_from_slice(&PROBE_COPYCHAIN_PATTERN_BYTES);
    }
    let mut replies = ReplyWriter::new();
    replies.readback_ready(poll_sequence, PROBE_COPYCHAIN_READBACK, &red);
    deliver(replies.bytes());

    assert_eq!(__crcbl_web_gpu_probe_copychain_state(), COPYCHAIN_READY);
    assert_eq!(copychain_bytes(), red);
    assert_eq!(&copychain_bytes()[..4], PROBE_COPYCHAIN_PATTERN_BYTES);
    // Red is a value a zero-initialised texture cannot hold — the evidence the
    // gate reads back that both copies ran.
    assert_ne!(PROBE_COPYCHAIN_PATTERN_BYTES, [0, 0, 0, 0]);
}

/// The fill probe's bytes, read the way JS reads them.
fn fill_bytes() -> Vec<u8> {
    let len = __crcbl_web_gpu_probe_fill_bytes_len() as usize;
    let ptr = __crcbl_web_gpu_probe_fill_bytes_ptr();
    if len == 0 {
        return Vec::new();
    }
    assert!(!ptr.is_null(), "the fill answered a length with no pointer");
    // SAFETY: `ptr` and `len` are this thread's `Probe::fill` bytes, which
    // nothing between the two calls above can have moved — neither export
    // allocates.
    let bytes = unsafe { core::slice::from_raw_parts(ptr, len) };
    bytes.to_vec()
}

/// **Every fill handle is generation four and distinct from the copy chain's**
/// — the two probes share generation 4 and the kinds they both use are given
/// distinct indices, so their live resources never collide in the shared page.
#[test]
fn the_fill_handles_are_generation_four_and_distinct_from_the_copychain() {
    for bits in [
        PROBE_FILL_STORAGE_BUFFER.to_bits(),
        PROBE_FILL_HOST_BUFFER.to_bits(),
        PROBE_FILL_SHADER_MODULE.to_bits(),
        PROBE_FILL_BIND_GROUP_LAYOUT.to_bits(),
        PROBE_FILL_BIND_GROUP.to_bits(),
        PROBE_FILL_PIPELINE_LAYOUT.to_bits(),
        PROBE_FILL_PIPELINE.to_bits(),
        PROBE_FILL_COMMAND_BUFFER.to_bits(),
        PROBE_FILL_QUEUE.to_bits(),
        PROBE_FILL_READBACK.to_bits(),
    ] {
        assert_eq!(bits >> 32, 4, "every fill handle is generation four");
    }
    // The buffer kind is shared with the copy chain (which uses indices 0 and
    // 1), so the fill's two buffers take 2 and 3 and must not collide.
    for (fill, chain) in [
        (
            PROBE_FILL_STORAGE_BUFFER.to_bits(),
            PROBE_COPYCHAIN_STORAGE_BUFFER.to_bits(),
        ),
        (
            PROBE_FILL_HOST_BUFFER.to_bits(),
            PROBE_COPYCHAIN_HOST_BUFFER.to_bits(),
        ),
        (
            PROBE_FILL_SHADER_MODULE.to_bits(),
            PROBE_COPYCHAIN_SHADER_MODULE.to_bits(),
        ),
        (
            PROBE_FILL_PIPELINE.to_bits(),
            PROBE_COPYCHAIN_PIPELINE.to_bits(),
        ),
        (
            PROBE_FILL_READBACK.to_bits(),
            PROBE_COPYCHAIN_READBACK.to_bits(),
        ),
    ] {
        assert_ne!(fill, chain, "a fill handle collides with the copy chain's");
    }
}

/// The fill half: **one export, a whole frame** that dispatches a pattern into
/// a storage buffer, zeroes its first half with a `clear_buffer`, and copies it
/// out. The `ClearBuffer` between the pass and the copy is the point.
#[test]
fn the_fill_export_encodes_the_dispatch_the_fill_and_the_copy() {
    open_device();
    assert_eq!(__crcbl_web_gpu_probe_fill(), 1);
    let commands = take_frame();
    let names: Vec<&str> = commands.iter().map(Command::name).collect();
    assert_eq!(
        names,
        vec![
            "CreateBuffer",
            "CreateBuffer",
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
            "ClearBuffer",
            "CopyBufferToBuffer",
            "Finish",
            "Submit",
            "RequestReadback",
        ],
        "the frame dispatches, fills half the buffer to zero, then copies and reads back"
    );
    // The fill zeroes exactly the first half of the storage buffer.
    assert!(commands.contains(&Command::ClearBuffer {
        buffer: PROBE_FILL_STORAGE_BUFFER,
        offset: 0,
        size: PROBE_FILL_ZEROED_BYTES,
    }));
}

/// A fill request before a device opens is refused and encodes nothing.
#[test]
fn a_fill_request_before_a_device_opens_is_refused_and_encodes_nothing() {
    assert_eq!(__crcbl_web_gpu_probe_fill(), 0);
    assert_eq!(__crcbl_web_gpu_stream_len(), 0);
    assert_eq!(__crcbl_web_gpu_probe_fill_state(), FILL_UNASKED);
}

/// The whole fill exchange through the exports alone: a `ReadbackReady`
/// carrying the first half zeroed and the second half still the pattern, which
/// reaches the bytes exports and is what the gate checks.
#[test]
fn the_fill_readback_reaches_the_bytes_exports_zeroed_then_pattern() {
    open_device();
    assert_eq!(__crcbl_web_gpu_probe_fill(), 1);
    let setup = take_frame();
    let poll_sequence = 2 + setup.len() as u64;
    assert_eq!(__crcbl_web_gpu_probe_fill_state(), FILL_REQUESTED);

    assert_eq!(__crcbl_web_gpu_probe_fill_poll(), 1);
    assert_eq!(__crcbl_web_gpu_probe_fill_state(), FILL_WAITING);
    assert_eq!(
        take_frame(),
        vec![Command::PollReadback {
            readback: PROBE_FILL_READBACK,
        }]
    );

    // The bytes a real `clearBuffer` over the first half would leave: zeros to
    // `PROBE_FILL_ZEROED_BYTES`, then the dispatch's pattern for the rest.
    let total = (PROBE_FILL_SLOTS as usize) * 4;
    let zeroed = PROBE_FILL_ZEROED_BYTES as usize;
    let mut filled = vec![0u8; zeroed];
    while filled.len() < total {
        filled.extend_from_slice(&PROBE_FILL_PATTERN_BYTES);
    }
    let mut replies = ReplyWriter::new();
    replies.readback_ready(poll_sequence, PROBE_FILL_READBACK, &filled);
    deliver(replies.bytes());

    assert_eq!(__crcbl_web_gpu_probe_fill_state(), FILL_READY);
    let bytes = fill_bytes();
    assert_eq!(bytes, filled);
    assert!(
        bytes[..zeroed].iter().all(|&byte| byte == 0),
        "the fill zeroed its whole sub-range"
    );
    assert_eq!(&bytes[zeroed..zeroed + 4], PROBE_FILL_PATTERN_BYTES);
    // The pattern is a value a zero fill cannot leave — the evidence the fill
    // stopped at its size and did not zero the whole buffer.
    assert_ne!(PROBE_FILL_PATTERN_BYTES, [0, 0, 0, 0]);
}

/// The depth probe's bytes, read the way JS reads them.
fn depth_bytes() -> Vec<u8> {
    let len = __crcbl_web_gpu_probe_depth_bytes_len() as usize;
    let ptr = __crcbl_web_gpu_probe_depth_bytes_ptr();
    if len == 0 {
        return Vec::new();
    }
    assert!(
        !ptr.is_null(),
        "the depth probe answered a length with no pointer"
    );
    // SAFETY: `ptr` and `len` are this thread's `Probe::depth` bytes, which
    // nothing between the two calls above can have moved — neither export
    // allocates.
    let bytes = unsafe { core::slice::from_raw_parts(ptr, len) };
    bytes.to_vec()
}

/// **Every depth handle is generation eight**, a generation past the indirect
/// probe's `7 << 32` and every probe before it: the atlas, its view, the host
/// buffer, the command buffer, the queue and the readback are all live at once
/// and none may land in another probe's slot in the shared page.
#[test]
fn the_depth_handles_are_a_generation_past_every_other_probe() {
    for bits in [
        PROBE_DEPTH_IMAGE.to_bits(),
        PROBE_DEPTH_IMAGE_VIEW.to_bits(),
        PROBE_DEPTH_BUFFER.to_bits(),
        PROBE_DEPTH_COMMAND_BUFFER.to_bits(),
        PROBE_DEPTH_QUEUE.to_bits(),
        PROBE_DEPTH_READBACK.to_bits(),
    ] {
        assert_eq!(bits >> 32, 8, "every depth handle is generation eight");
    }
    // A generation clear of the indirect probe (`7 << 32`), the nearest
    // neighbour.
    assert_ne!(PROBE_DEPTH_IMAGE.to_bits(), PROBE_INDIRECT_IMAGE.to_bits());
}

/// **The copy names the depth plane and the whole subresource**, which is
/// what WebGPU permits and nothing else: an `'all'` aspect or a partial
/// region is refused by the replayer or by the browser, and either way the
/// atlas comes back as nothing.
#[test]
fn the_depth_copy_names_the_depth_aspect_of_the_whole_subresource() {
    let copy = probe_depth_copy();
    assert_eq!(copy.image_subresource.aspect, ImageAspect::DEPTH);
    assert_eq!(copy.image_offset, Offset3d { x: 0, y: 0, z: 0 });
    assert_eq!(
        copy.image_extent,
        Extent3d::d2(PROBE_DEPTH_SIZE, PROBE_DEPTH_SIZE)
    );
    // Tightly packed, and the row that produces is already aligned to
    // WebGPU's `bytesPerRow` rule — a fixed number in the specification
    // rather than a limit anything reports, and one the seam has no padding
    // field to satisfy any other way.
    const BYTES_PER_ROW_ALIGNMENT: u32 = 256;
    assert_eq!(copy.buffer_row_length, 0);
    assert_eq!(
        PROBE_DEPTH_SIZE * 4 % BYTES_PER_ROW_ALIGNMENT,
        0,
        "a depth32float row {PROBE_DEPTH_SIZE} texels wide must already be aligned"
    );
}

/// The depth half: **one export, a whole frame** that clears a `depth32float`
/// atlas and copies its depth plane out. No pipeline and no draw — the clear
/// is the write.
#[test]
fn the_depth_export_encodes_the_clear_pass_and_the_plane_copy() {
    open_device();
    assert_eq!(__crcbl_web_gpu_probe_depth(), 1);
    let commands = take_frame();
    let names: Vec<&str> = commands.iter().map(Command::name).collect();
    assert_eq!(
        names,
        vec![
            "CreateImage",
            "CreateImageView",
            "CreateBuffer",
            "CreateCommandEncoder",
            "BeginRenderPass",
            "EndRenderPass",
            "CopyImageToBuffer",
            "Finish",
            "Submit",
            "RequestReadback",
        ],
        "the frame clears a depth attachment and copies its plane out"
    );
    let want = probe_depth_copy();
    assert!(
        commands.iter().any(|command| matches!(
            command,
            Command::CopyImageToBuffer {
                buffer,
                buffer_offset,
                buffer_row_length,
                buffer_image_height,
                image,
                image_subresource,
                image_offset,
                image_extent,
            } if *buffer == want.buffer
                && *buffer_offset == want.buffer_offset
                && *buffer_row_length == want.buffer_row_length
                && *buffer_image_height == want.buffer_image_height
                && *image == want.image
                && *image_subresource == want.image_subresource
                && *image_offset == want.image_offset
                && *image_extent == want.image_extent
        )),
        "the frame carries the depth-plane copy field for field"
    );
    // The pass has NO colour attachment and a stored depth one. Both halves
    // matter: a colour attachment beside it would make the readback a colour
    // readback, and a discarded depth attachment leaves the plane undefined.
    let pass = commands
        .iter()
        .find_map(|command| match command {
            Command::BeginRenderPass {
                color_attachments,
                depth_stencil_attachment,
                ..
            } => Some((color_attachments.clone(), *depth_stencil_attachment)),
            _ => None,
        })
        .expect("the frame begins a render pass");
    assert!(pass.0.is_empty(), "the depth pass has no colour attachment");
    assert_eq!(pass.1, Some(probe_depth_attachment()));
}

/// A depth request before a device opens is refused and encodes nothing.
#[test]
fn a_depth_request_before_a_device_opens_is_refused_and_encodes_nothing() {
    assert_eq!(__crcbl_web_gpu_probe_depth(), 0);
    assert_eq!(__crcbl_web_gpu_stream_len(), 0);
    assert_eq!(__crcbl_web_gpu_probe_depth_state(), DEPTH_UNASKED);
}

/// The whole depth exchange through the exports alone: request, poll, and a
/// `ReadbackReady` carrying [`PROBE_DEPTH_CLEAR`] for every texel, which
/// reaches the bytes exports. A `cargo test` has no `navigator.gpu`, so the
/// replayer is stood in for by a `ReplyWriter`.
#[test]
fn the_depth_readback_reaches_the_bytes_exports_as_the_cleared_depth() {
    open_device();
    assert_eq!(__crcbl_web_gpu_probe_depth(), 1);
    let setup = take_frame();
    let poll_sequence = 2 + setup.len() as u64;
    assert_eq!(__crcbl_web_gpu_probe_depth_state(), DEPTH_REQUESTED);

    assert_eq!(__crcbl_web_gpu_probe_depth_poll(), 1);
    assert_eq!(__crcbl_web_gpu_probe_depth_state(), DEPTH_WAITING);
    assert_eq!(
        take_frame(),
        vec![Command::PollReadback {
            readback: PROBE_DEPTH_READBACK,
        }]
    );

    let texels = (PROBE_DEPTH_SIZE as usize) * (PROBE_DEPTH_SIZE as usize);
    let mut cleared = Vec::new();
    for _ in 0..texels {
        cleared.extend_from_slice(&PROBE_DEPTH_CLEAR.to_le_bytes());
    }
    let mut replies = ReplyWriter::new();
    replies.readback_ready(poll_sequence, PROBE_DEPTH_READBACK, &cleared);
    deliver(replies.bytes());

    assert_eq!(__crcbl_web_gpu_probe_depth_state(), DEPTH_READY);
    assert_eq!(depth_bytes(), cleared);
    // The clear value is neither of the two numbers an unwritten depth plane
    // holds, which is what makes the gate's comparison evidence.
    const { assert!(PROBE_DEPTH_CLEAR > 0.0 && PROBE_DEPTH_CLEAR < 1.0) };
}

/// The stencil probe's bytes, read the way JS reads them.
fn stencil_bytes() -> Vec<u8> {
    let len = __crcbl_web_gpu_probe_stencil_bytes_len() as usize;
    let ptr = __crcbl_web_gpu_probe_stencil_bytes_ptr();
    if len == 0 {
        return Vec::new();
    }
    assert!(
        !ptr.is_null(),
        "the stencil probe answered a length with no pointer"
    );
    // SAFETY: `ptr` and `len` are this thread's `Probe::stencil` bytes, which
    // nothing between the two calls above can have moved — neither export
    // allocates.
    let bytes = unsafe { core::slice::from_raw_parts(ptr, len) };
    bytes.to_vec()
}

/// How [`PROBE_STENCIL_WGSL`] spells one `Rgba8Unorm` colour: each channel as
/// its byte over the format's maximum, in `r, g, b, a` order.
///
/// Built here from the byte constants rather than copied out of the shader,
/// so the assertions below compare the string with the values the gate reads
/// back instead of with themselves.
fn wgsl_colour(bytes: [u8; 4]) -> String {
    format!(
        "vec4<f32>({}.0/255.0, {}.0/255.0, {}.0/255.0, {}.0/255.0)",
        bytes[0], bytes[1], bytes[2], bytes[3]
    )
}

/// **The shader paints the two colours the gate tells apart, on the right
/// sides of the `select`.**
///
/// The whole `select(…)` is matched rather than the two colours separately:
/// with the arms swapped each colour is still present, the shader still
/// compiles, and the probe reports the exact opposite of what happened.
#[test]
fn the_stencil_wgsl_paints_the_colours_the_gate_asserts() {
    let select = format!(
        "select({}, {}, vertex < 3u)",
        wgsl_colour(PROBE_STENCIL_SECOND_BYTES),
        wgsl_colour(PROBE_STENCIL_FIRST_BYTES),
    );
    assert!(
        PROBE_STENCIL_WGSL.contains(&select),
        "the WGSL gives vertices 0..3 the first colour and 3..6 the second: {PROBE_STENCIL_WGSL}"
    );
}

/// **The clear the pass loads with is the background byte for byte**, so a
/// texel no draw reached reads back as the value the gate calls "neither
/// reference took effect" rather than as something near it.
#[test]
fn the_stencil_clear_is_the_background_colour_the_gate_asserts() {
    let clear = probe_stencil_clear_value();
    for (channel, byte) in clear.color.iter().zip(PROBE_STENCIL_BACKGROUND_BYTES) {
        let encoded = (channel * 255.0).round() as u8;
        assert_eq!(encoded, byte, "the clear encodes to the background bytes");
    }
    assert_eq!(clear.stencil, PROBE_STENCIL_CLEARED);
}

/// **No two of the three colours are a channel permutation of each other**,
/// so a path that swapped `r` and `b` on the way out cannot turn one reading
/// into another — which would make the probe report a pass for a failure.
/// Each channel is also a mid-tone, away from the `0` and `255` an untouched
/// or saturated one reads as.
#[test]
fn the_three_stencil_colours_survive_a_channel_swap() {
    let sorted = |bytes: [u8; 4]| {
        let mut rgb = [bytes[0], bytes[1], bytes[2]];
        rgb.sort_unstable();
        rgb
    };
    let background = sorted(PROBE_STENCIL_BACKGROUND_BYTES);
    let first = sorted(PROBE_STENCIL_FIRST_BYTES);
    let second = sorted(PROBE_STENCIL_SECOND_BYTES);
    assert_ne!(background, first);
    assert_ne!(background, second);
    assert_ne!(first, second);
    for bytes in [
        PROBE_STENCIL_BACKGROUND_BYTES,
        PROBE_STENCIL_FIRST_BYTES,
        PROBE_STENCIL_SECOND_BYTES,
    ] {
        let [r, g, b, a] = bytes;
        assert_eq!(a, 255, "every colour is opaque");
        assert!(
            r != g && g != b && r != b,
            "the three channels differ: {bytes:?}"
        );
        for channel in [r, g, b] {
            assert!(
                channel > 0 && channel < 255,
                "every channel is a mid-tone: {bytes:?}"
            );
        }
    }
}

/// **Every stencil handle is generation nine**, a generation past the depth
/// probe's `8 << 32` and every probe before it: the two images, their two
/// views, the readback buffer, the command buffer, the queue and the readback
/// are all live at once and none may land in another probe's slot in the
/// shared page.
#[test]
fn the_stencil_handles_are_a_generation_past_every_other_probe() {
    for bits in [
        PROBE_STENCIL_IMAGE.to_bits(),
        PROBE_STENCIL_IMAGE_VIEW.to_bits(),
        PROBE_STENCIL_PLANE_IMAGE.to_bits(),
        PROBE_STENCIL_PLANE_VIEW.to_bits(),
        PROBE_STENCIL_BUFFER.to_bits(),
        PROBE_STENCIL_SHADER_MODULE.to_bits(),
        PROBE_STENCIL_PIPELINE_LAYOUT.to_bits(),
        PROBE_STENCIL_PIPELINE.to_bits(),
        PROBE_STENCIL_COMMAND_BUFFER.to_bits(),
        PROBE_STENCIL_QUEUE.to_bits(),
        PROBE_STENCIL_READBACK.to_bits(),
    ] {
        assert_eq!(bits >> 32, 9, "every stencil handle is generation nine");
    }
    // The two images and the two views share a generation, so their indices
    // are what keeps them apart.
    assert_ne!(
        PROBE_STENCIL_IMAGE.to_bits(),
        PROBE_STENCIL_PLANE_IMAGE.to_bits()
    );
    assert_ne!(
        PROBE_STENCIL_IMAGE_VIEW.to_bits(),
        PROBE_STENCIL_PLANE_VIEW.to_bits()
    );
    // A generation clear of the depth probe (`8 << 32`), the nearest
    // neighbour.
    assert_ne!(PROBE_STENCIL_IMAGE.to_bits(), PROBE_DEPTH_IMAGE.to_bits());
}

/// **The pipeline compares `Equal`, writes no stencil back, and carries no
/// reference of its own to compete with the pass's.**
///
/// Each of those is load-bearing: a comparison other than `Equal` would let
/// the miss through, and a non-zero write mask would let the first draw
/// change the plane the second is tested against. The reference is absent by
/// construction — `StencilState` has no such field — so what is checkable
/// here is the other half: both of the probe's values differ from
/// [`stencil::INITIAL_REFERENCE`](crcbl_hal::stencil::INITIAL_REFERENCE),
/// which is what a pass whose `setStencilReference` never arrived would
/// compare against.
#[test]
fn the_stencil_pipeline_can_only_be_satisfied_by_the_per_pass_reference() {
    let stencil = probe_stencil_pipeline_desc()
        .depth_stencil
        .and_then(|ds| ds.stencil)
        .expect("the stencil pipeline has a stencil state");
    assert_eq!(stencil.front, stencil.back);
    assert_eq!(stencil.front.compare, CompareOp::Equal);
    assert_eq!(stencil.write_mask, 0, "nothing writes the plane back");
    assert_eq!(stencil.read_mask, PROBE_STENCIL_READ_MASK);
    // The two values are distinct, so each of the gate's three readings has
    // exactly one cause.
    assert_ne!(PROBE_STENCIL_CLEARED, PROBE_STENCIL_MISS);
    // And neither is the initial reference a fresh pass holds, so a probe
    // whose references never arrived cannot look like one whose did.
    assert_ne!(PROBE_STENCIL_CLEARED, crcbl_hal::stencil::INITIAL_REFERENCE);
    assert_ne!(PROBE_STENCIL_MISS, crcbl_hal::stencil::INITIAL_REFERENCE);
}

/// The stencil half: **one export, a whole frame** whose two draws are each
/// preceded by a `SetStencilReference`, in that order — and whose first one
/// comes before the pipeline bind, so a replayer that reset the reference on
/// a bind would show up in the readback.
#[test]
fn the_stencil_export_encodes_a_reference_before_each_draw() {
    open_device();
    assert_eq!(__crcbl_web_gpu_probe_stencil(), 1);
    let commands = take_frame();
    let names: Vec<&str> = commands.iter().map(Command::name).collect();
    assert_eq!(
        names,
        vec![
            "CreateImage",
            "CreateImageView",
            "CreateImage",
            "CreateImageView",
            "CreateBuffer",
            "CreateShaderModule",
            "CreatePipelineLayout",
            "CreateGraphicsPipeline",
            "CreateCommandEncoder",
            "BeginRenderPass",
            "SetStencilReference",
            "BindGraphicsPipeline",
            "Draw",
            "SetStencilReference",
            "Draw",
            "EndRenderPass",
            "CopyImageToBuffer",
            "Finish",
            "Submit",
            "RequestReadback",
        ],
        "each draw is preceded by its own stencil reference"
    );
    // The values and their order, which the name list above cannot see. The
    // matching reference comes first: reversing the two would make "the
    // stencil test is not enabled" and "both references were applied" produce
    // the same texel.
    let references: Vec<u32> = commands
        .iter()
        .filter_map(|command| match command {
            Command::SetStencilReference { reference } => Some(*reference),
            _ => None,
        })
        .collect();
    assert_eq!(references, vec![PROBE_STENCIL_CLEARED, PROBE_STENCIL_MISS]);
    // The two draws cover the same triangle from different vertex ranges, so
    // the colour is the only thing that differs between them.
    let draws: Vec<(u32, u32)> = commands
        .iter()
        .filter_map(|command| match command {
            Command::Draw { vertices, .. } => Some((vertices.start, vertices.end)),
            _ => None,
        })
        .collect();
    assert_eq!(draws, vec![(0, 3), (3, 6)]);
    // The pass clears the stencil plane and stores it, and has the colour
    // target the copy afterwards reads.
    let pass = commands
        .iter()
        .find_map(|command| match command {
            Command::BeginRenderPass {
                color_attachments,
                depth_stencil_attachment,
                ..
            } => Some((color_attachments.clone(), *depth_stencil_attachment)),
            _ => None,
        })
        .expect("the frame begins a render pass");
    assert_eq!(pass.0, vec![probe_stencil_color_attachment()]);
    assert_eq!(pass.1, Some(probe_stencil_attachment()));
}

/// A stencil request before a device opens is refused and encodes nothing.
#[test]
fn a_stencil_request_before_a_device_opens_is_refused_and_encodes_nothing() {
    assert_eq!(__crcbl_web_gpu_probe_stencil(), 0);
    assert_eq!(__crcbl_web_gpu_stream_len(), 0);
    assert_eq!(__crcbl_web_gpu_probe_stencil_state(), STENCIL_UNASKED);
}

/// The whole stencil exchange through the exports alone: request, poll, and a
/// `ReadbackReady` carrying the first draw's colour for every texel, which
/// reaches the bytes exports. A `cargo test` has no `navigator.gpu`, so the
/// replayer is stood in for by a `ReplyWriter` — which is why this proves the
/// state machine and the browser gate proves the value.
#[test]
fn the_stencil_readback_reaches_the_bytes_exports_as_the_first_draws_colour() {
    open_device();
    assert_eq!(__crcbl_web_gpu_probe_stencil(), 1);
    let setup = take_frame();
    let poll_sequence = 2 + setup.len() as u64;
    assert_eq!(__crcbl_web_gpu_probe_stencil_state(), STENCIL_REQUESTED);

    assert_eq!(__crcbl_web_gpu_probe_stencil_poll(), 1);
    assert_eq!(__crcbl_web_gpu_probe_stencil_state(), STENCIL_WAITING);
    assert_eq!(
        take_frame(),
        vec![Command::PollReadback {
            readback: PROBE_STENCIL_READBACK,
        }]
    );

    let texels = (PROBE_STENCIL_SIZE as usize) * (PROBE_STENCIL_SIZE as usize);
    let mut masked = Vec::new();
    for _ in 0..texels {
        masked.extend_from_slice(&PROBE_STENCIL_FIRST_BYTES);
    }
    let mut replies = ReplyWriter::new();
    replies.readback_ready(poll_sequence, PROBE_STENCIL_READBACK, &masked);
    deliver(replies.bytes());

    assert_eq!(__crcbl_web_gpu_probe_stencil_state(), STENCIL_READY);
    assert_eq!(stencil_bytes(), masked);
    assert_eq!(&stencil_bytes()[..4], PROBE_STENCIL_FIRST_BYTES);
}

/// The occlusion probe's readback bytes, read the way JS reads them.
fn occlusion_bytes() -> Vec<u8> {
    let len = __crcbl_web_gpu_probe_occlusion_bytes_len() as usize;
    let ptr = __crcbl_web_gpu_probe_occlusion_bytes_ptr();
    if len == 0 {
        return Vec::new();
    }
    assert!(
        !ptr.is_null(),
        "the occlusion probe answered a length with no pointer"
    );
    // SAFETY: `ptr` and `len` are this thread's `Probe::occlusion` bytes,
    // which nothing between the two calls above can have moved — neither
    // export allocates.
    let bytes = unsafe { core::slice::from_raw_parts(ptr, len) };
    bytes.to_vec()
}

/// The occlusion probe's direct-read values, read the way JS reads them.
fn occlusion_values() -> Vec<u8> {
    let len = __crcbl_web_gpu_probe_occlusion_values_len() as usize;
    let ptr = __crcbl_web_gpu_probe_occlusion_values_ptr();
    if len == 0 {
        return Vec::new();
    }
    assert!(
        !ptr.is_null(),
        "the occlusion probe answered a values length with no pointer"
    );
    // SAFETY: as `occlusion_bytes`, on `Probe::occlusion_values`.
    let bytes = unsafe { core::slice::from_raw_parts(ptr, len) };
    bytes.to_vec()
}

/// An occlusion request before a device opens is refused and encodes nothing.
#[test]
fn an_occlusion_request_before_a_device_opens_is_refused_and_encodes_nothing() {
    assert_eq!(__crcbl_web_gpu_probe_occlusion(), 0);
    assert_eq!(__crcbl_web_gpu_stream_len(), 0);
    assert_eq!(__crcbl_web_gpu_probe_occlusion_state(), OCCLUSION_UNASKED);
    assert_eq!(
        __crcbl_web_gpu_probe_occlusion_values_state(),
        OCCLUSION_VALUES_UNASKED
    );
}

/// **The setup frame is the whole spine, in the order a caller records it.**
///
/// The set, the two buffers, the sentinel upload, the encoder, the reset over
/// the whole range, the resolve over the sentinel, the copy, the finish, the
/// submit, the readback request and the direct-read ask — and the reset is in
/// there although WebGPU has no reset, because the seam requires every caller
/// to record one and a frame that skipped it would not be the frame a caller
/// writes.
#[test]
fn the_occlusion_export_encodes_the_whole_query_spine() {
    open_device();
    assert_eq!(__crcbl_web_gpu_probe_occlusion(), 1);
    let frame = take_frame();
    let names: Vec<&str> = frame.iter().map(Command::name).collect();
    assert_eq!(
        names,
        vec![
            "CreateQuerySet",
            "CreateBuffer",
            "CreateBuffer",
            "WriteBuffer",
            "CreateCommandEncoder",
            "ResetQuerySet",
            "ResolveQuerySet",
            "CopyBufferToBuffer",
            "Finish",
            "Submit",
            "RequestReadback",
            "QueryResults",
        ],
    );
    assert_eq!(
        frame[0],
        Command::CreateQuerySet {
            set: PROBE_OCCLUSION_SET,
            label: Some("crcbl-webgpu occlusion set".into()),
            kind: QueryKind::Occlusion,
            count: PROBE_OCCLUSION_QUERIES,
        }
    );
    assert_eq!(
        frame[6],
        Command::ResolveQuerySet {
            set: PROBE_OCCLUSION_SET,
            first_query: 0,
            query_count: PROBE_OCCLUSION_QUERIES,
            dst: PROBE_OCCLUSION_RESOLVE_BUFFER,
            dst_offset: 0,
        }
    );
    assert_eq!(
        frame[11],
        Command::QueryResults {
            set: PROBE_OCCLUSION_SET,
            first_query: 0,
            query_count: PROBE_OCCLUSION_QUERIES,
        }
    );
    assert_eq!(__crcbl_web_gpu_probe_occlusion_state(), OCCLUSION_REQUESTED);
    assert_eq!(
        __crcbl_web_gpu_probe_occlusion_values_state(),
        OCCLUSION_VALUES_WAITING
    );
}

/// **A device without `timestamp-query` encodes nothing at all**, and says
/// which of the two reasons that was.
///
/// The distinction the export exists for: a probe that quietly did nothing
/// and a browser that cannot serve one read the same from outside, so the
/// supported flag is what the gate reads to tell "this browser has no
/// timestamps" from "the request never happened". A set of another kind
/// encoded here instead would let the whole group pass while proving nothing
/// about timestamps.
#[test]
fn a_timestamp_request_without_the_feature_encodes_nothing_and_says_why() {
    open_device();
    assert_eq!(__crcbl_web_gpu_probe_timestamp_supported(), 0);
    assert_eq!(__crcbl_web_gpu_probe_timestamp(), 0);
    assert!(take_frame().is_empty(), "a refused request encodes nothing");
    assert_eq!(
        __crcbl_web_gpu_probe_timestamp_state(),
        TIMESTAMP_UNSUPPORTED
    );
    assert_eq!(__crcbl_web_gpu_probe_timestamp_len(), 0);
}

/// **The timed frame is a pass that names both of its queries, and the read
/// that follows it** — the whole of `Capability::TimestampQuery` on this
/// backend, as a command stream.
///
/// The set, the encoder, the reset the seam requires of every caller, the
/// pass carrying its [`PassTimestampWrites`], the finish, the submit and the
/// direct read. The pass command is asserted whole rather than by name: a
/// `BeginComputePass` that arrived with `timestamp_writes: None` would give
/// the same command names and replay as a pass that runs and measures
/// nothing, which is the outcome this capability was refused over.
#[test]
fn the_timestamp_export_encodes_a_pass_that_names_both_its_queries() {
    grant(&granted("has timestamps"));
    assert_eq!(__crcbl_web_gpu_probe_device(), 1);
    assert_eq!(take_frame().len(), 1);
    let mut replies = ReplyWriter::new();
    replies.device(
        1,
        &DeviceCaps {
            features: Features::COMPUTE | Features::TIMESTAMP_QUERY,
            ..device_caps()
        },
    );
    deliver(replies.bytes());
    assert_eq!(__crcbl_web_gpu_probe_device_state(), DEVICE_OPENED);

    assert_eq!(__crcbl_web_gpu_probe_timestamp_supported(), 1);
    assert_eq!(__crcbl_web_gpu_probe_timestamp(), 1);
    let frame = take_frame();
    let names: Vec<&str> = frame.iter().map(Command::name).collect();
    assert_eq!(
        names,
        vec![
            "CreateQuerySet",
            "CreateCommandEncoder",
            "ResetQuerySet",
            "BeginComputePass",
            "EndComputePass",
            "Finish",
            "Submit",
            "QueryResults",
        ],
    );
    assert_eq!(
        frame[0],
        Command::CreateQuerySet {
            set: PROBE_TIMESTAMP_SET,
            label: Some("crcbl-webgpu timestamp set".into()),
            kind: QueryKind::Timestamp,
            count: PROBE_TIMESTAMP_QUERIES,
        }
    );
    assert_eq!(
        frame[3],
        Command::BeginComputePass {
            label: Some("crcbl-webgpu timed pass".into()),
            timestamp_writes: Some(PassTimestampWrites {
                set: PROBE_TIMESTAMP_SET,
                beginning_of_pass: 0,
                end_of_pass: 1,
            }),
        }
    );
    assert_eq!(
        frame[7],
        Command::QueryResults {
            set: PROBE_TIMESTAMP_SET,
            first_query: 0,
            query_count: PROBE_TIMESTAMP_QUERIES,
        }
    );
    assert_eq!(__crcbl_web_gpu_probe_timestamp_state(), TIMESTAMP_WAITING);

    // And the answer reaches the bytes exports, in the order it was sent:
    // the opening tick first, the closing one second.
    let mut replies = ReplyWriter::new();
    // Sequence 9: the enumeration spent 0 and the device request 1, then
    // the seven commands of the frame above, so the awaited read is ninth.
    replies.query_results(9, PROBE_TIMESTAMP_SET, 0, &[41, 99]);
    deliver(replies.bytes());
    assert_eq!(__crcbl_web_gpu_probe_timestamp_state(), TIMESTAMP_READY);
    assert_eq!(__crcbl_web_gpu_probe_timestamp_len(), 16);
    let ptr = __crcbl_web_gpu_probe_timestamp_ptr();
    assert!(!ptr.is_null());
    // SAFETY: the length above is the probe's own, and nothing has called
    // back into wasm since it was read.
    let bytes = unsafe { core::slice::from_raw_parts(ptr, 16) };
    let ticks: Vec<u64> = bytes
        .as_chunks::<8>()
        .0
        .iter()
        .map(|word| u64::from_le_bytes(*word))
        .collect();
    assert_eq!(ticks, vec![41, 99]);
}

/// **The shader writes the loop it is timed for.** The WGSL is a string, so
/// nothing but this holds it to the constants above — and a loop a compiler
/// is free to delete would leave the busy pass as empty as the idle one,
/// which is a measurement of nothing that reads exactly like a measurement.
#[test]
fn the_pass_span_shader_writes_the_loop_it_is_timed_for() {
    for (name, expected) in [
        (
            "the loop bound",
            format!("i < {PROBE_PASS_SPAN_ITERATIONS}u"),
        ),
        (
            "the dependent step",
            format!("acc = acc * {PROBE_PASS_SPAN_MULTIPLIER}u + {PROBE_PASS_SPAN_INCREMENT}u"),
        ),
        (
            "the store that keeps it",
            format!("out[gid.x % {PROBE_PASS_SPAN_SLOTS}u] = acc"),
        ),
        (
            "one invocation per slot",
            format!("@workgroup_size({PROBE_PASS_SPAN_SLOTS})"),
        ),
    ] {
        assert!(
            PROBE_PASS_SPAN_WGSL.contains(&expected),
            "{name}: the shader does not write `{expected}`, so the pass being timed is not \
             the one these constants describe"
        );
    }
    assert_eq!(
        PROBE_PASS_SPAN_PIPELINE_DESC.workgroup_size,
        [PROBE_PASS_SPAN_SLOTS, 1, 1],
        "the descriptor's workgroup size disagrees with the module's"
    );
}

/// **Every pass gets two queries of its own, and no two passes share one.**
/// The layout is arithmetic in one function and the JS side reads the array
/// with the same view of it, so a collision here would have two passes
/// overwriting each other's boundaries and the difference between them
/// reading as a plausible number.
///
/// Monotonic as well as distinct, because the run order the gate reads the
/// array as depends on it: submission `0`'s queries all precede submission
/// `1`'s, and inside a submission the empty passes precede the busy ones.
#[test]
fn every_pass_span_pass_gets_two_queries_of_its_own() {
    let mut seen: Vec<u32> = Vec::new();
    for submit in 0..PROBE_PASS_SPAN_SUBMITS {
        for busy in [false, true] {
            for pass in 0..PROBE_PASS_SPAN_PASSES {
                let opening = probe_pass_span_query(submit, busy, pass);
                seen.push(opening);
                seen.push(opening + 1);
            }
        }
    }
    assert_eq!(
        seen,
        (0..PROBE_PASS_SPAN_QUERIES).collect::<Vec<u32>>(),
        "the query layout is not the whole set in encode order"
    );
    assert_eq!(
        PROBE_PASS_SPAN_SUBMITS, 2,
        "`probe_pass_span_command_buffer` names two command buffers and no more"
    );
    assert_ne!(
        PROBE_PASS_SPAN_COMMAND_BUFFER, PROBE_PASS_SPAN_COMMAND_BUFFER_SECOND,
        "both submissions' command buffers are live at once, so they cannot share a handle"
    );
}

/// A device without `timestamp-query` gets no set of another kind —
/// `a_timestamp_request_without_the_feature_encodes_nothing_and_says_why`'s
/// claim for this probe's frame, and for its reason.
#[test]
fn a_pass_span_request_without_the_feature_encodes_nothing_and_says_why() {
    open_device();
    assert_eq!(__crcbl_web_gpu_probe_pass_span_supported(), 0);
    assert_eq!(__crcbl_web_gpu_probe_pass_span(64), 0);
    assert!(take_frame().is_empty(), "a refused request encodes nothing");
    assert_eq!(
        __crcbl_web_gpu_probe_pass_span_state(),
        PASS_SPAN_UNSUPPORTED
    );
    assert_eq!(__crcbl_web_gpu_probe_pass_span_len(), 0);
}

/// **Two submissions of timed passes, and one read that covers every
/// boundary** — the measuring frame as a command stream.
///
/// The pipeline's resources, then a command encoder per submission, the
/// reset the seam requires of every caller, the empty passes, the passes
/// that bind and dispatch, a finish and a submit each, and the direct read.
/// The two kinds of pass are asserted whole rather than by name: a busy pass
/// that lost its `Dispatch`, or an idle pass that gained one, would give the
/// same names and replay as a frame measuring one thing twice.
#[test]
fn the_pass_span_export_encodes_two_submissions_of_timed_passes() {
    grant(&granted("has timestamps"));
    assert_eq!(__crcbl_web_gpu_probe_device(), 1);
    assert_eq!(take_frame().len(), 1);
    let mut replies = ReplyWriter::new();
    replies.device(
        1,
        &DeviceCaps {
            features: Features::COMPUTE | Features::TIMESTAMP_QUERY,
            ..device_caps()
        },
    );
    deliver(replies.bytes());
    assert_eq!(__crcbl_web_gpu_probe_device_state(), DEVICE_OPENED);

    assert_eq!(__crcbl_web_gpu_probe_pass_span_supported(), 1);
    assert_eq!(__crcbl_web_gpu_probe_pass_span(7), 1);
    let frame = take_frame();
    let names: Vec<&str> = frame.iter().map(Command::name).collect();

    let mut expected = vec![
        "CreateQuerySet",
        "CreateBuffer",
        "CreateShaderModule",
        "CreateBindGroupLayout",
        "CreateBindGroup",
        "CreatePipelineLayout",
        "CreateComputePipeline",
    ];
    for submit in 0..PROBE_PASS_SPAN_SUBMITS {
        expected.push("CreateCommandEncoder");
        if submit == 0 {
            expected.push("ResetQuerySet");
        }
        for _ in 0..PROBE_PASS_SPAN_PASSES {
            expected.push("BeginComputePass");
            expected.push("EndComputePass");
        }
        for _ in 0..PROBE_PASS_SPAN_PASSES {
            expected.push("BeginComputePass");
            expected.push("BindComputePipeline");
            expected.push("BindGroup");
            expected.push("Dispatch");
            expected.push("EndComputePass");
        }
        expected.push("Finish");
        expected.push("Submit");
    }
    expected.push("QueryResults");
    assert_eq!(names, expected);

    assert_eq!(
        frame[0],
        Command::CreateQuerySet {
            set: PROBE_PASS_SPAN_SET,
            label: Some("crcbl-webgpu pass-span set".into()),
            kind: QueryKind::Timestamp,
            count: PROBE_PASS_SPAN_QUERIES,
        }
    );
    // The first empty pass of the first submission, and the first busy one:
    // the two differ in what they record and in nothing else, which is what
    // makes the difference between their spans attributable to the work.
    let idle = names
        .iter()
        .position(|name| *name == "BeginComputePass")
        .expect("the frame opens a pass");
    assert_eq!(
        frame[idle],
        Command::BeginComputePass {
            label: Some(PROBE_PASS_SPAN_PASS_LABEL.into()),
            timestamp_writes: Some(PassTimestampWrites {
                set: PROBE_PASS_SPAN_SET,
                beginning_of_pass: probe_pass_span_query(0, false, 0),
                end_of_pass: probe_pass_span_query(0, false, 0) + 1,
            }),
        }
    );
    let busy = idle + (PROBE_PASS_SPAN_PASSES as usize) * 2;
    assert_eq!(
        frame[busy],
        Command::BeginComputePass {
            label: Some(PROBE_PASS_SPAN_PASS_LABEL.into()),
            timestamp_writes: Some(PassTimestampWrites {
                set: PROBE_PASS_SPAN_SET,
                beginning_of_pass: probe_pass_span_query(0, true, 0),
                end_of_pass: probe_pass_span_query(0, true, 0) + 1,
            }),
        }
    );
    assert_eq!(frame[busy + 3], Command::Dispatch { x: 7, y: 1, z: 1 });

    // Every pass in the frame names a distinct pair, covering the set.
    let mut written: Vec<u32> = frame
        .iter()
        .filter_map(|command| match command {
            Command::BeginComputePass {
                timestamp_writes: Some(writes),
                ..
            } => Some([writes.beginning_of_pass, writes.end_of_pass]),
            _ => None,
        })
        .flatten()
        .collect();
    written.sort_unstable();
    assert_eq!(written, (0..PROBE_PASS_SPAN_QUERIES).collect::<Vec<u32>>());

    assert_eq!(
        frame[frame.len() - 1],
        Command::QueryResults {
            set: PROBE_PASS_SPAN_SET,
            first_query: 0,
            query_count: PROBE_PASS_SPAN_QUERIES,
        }
    );
    assert_eq!(__crcbl_web_gpu_probe_pass_span_state(), PASS_SPAN_WAITING);

    // And the answer reaches the bytes exports. Sequence: the enumeration
    // spent 0 and the device request 1, so the frame above starts at 2 and
    // the awaited read is its last command.
    let read = 2 + (frame.len() as u64) - 1;
    let ticks: Vec<u64> = (0..u64::from(PROBE_PASS_SPAN_QUERIES))
        .map(|query| 1_000 + query)
        .collect();
    let mut replies = ReplyWriter::new();
    replies.query_results(read, PROBE_PASS_SPAN_SET, 0, &ticks);
    deliver(replies.bytes());
    assert_eq!(__crcbl_web_gpu_probe_pass_span_state(), PASS_SPAN_READY);
    let len = __crcbl_web_gpu_probe_pass_span_len() as usize;
    assert_eq!(len, ticks.len() * 8);
    let ptr = __crcbl_web_gpu_probe_pass_span_ptr();
    assert!(!ptr.is_null());
    // SAFETY: the length above is the probe's own, and nothing has called
    // back into wasm since it was read.
    let bytes = unsafe { core::slice::from_raw_parts(ptr, len) };
    let read_back: Vec<u64> = bytes
        .as_chunks::<8>()
        .0
        .iter()
        .map(|word| u64::from_le_bytes(*word))
        .collect();
    assert_eq!(read_back, ticks);
}

/// **The sentinel covers the whole destination**, so a resolve that reached
/// only part of it leaves the rest saying so rather than reading as a zero the
/// resolve wrote. And the sentinel is not zero, which is the value the gate
/// asserts the resolve produces.
#[test]
fn the_occlusion_sentinel_covers_the_destination_and_is_not_the_answer() {
    let sentinel = probe_occlusion_sentinel_bytes();
    assert_eq!(sentinel.len() as u64, PROBE_OCCLUSION_BYTES);
    assert_eq!(sentinel.len() as u64, probe_occlusion_copy().size);
    assert_eq!(
        sentinel.len() as u64,
        probe_occlusion_resolve_buffer_desc().size
    );
    assert!(
        sentinel
            .iter()
            .all(|byte| *byte == PROBE_OCCLUSION_SENTINEL)
    );
    assert_ne!(PROBE_OCCLUSION_SENTINEL, 0);
}

/// **The resolve destination carries the usage WebGPU demands of one.**
/// `QUERY_RESOLVE` is the bit the replayer refuses a resolve without, and the
/// two transfer bits are what let the sentinel in and the values out.
#[test]
fn the_occlusion_resolve_destination_is_usable_as_one() {
    let desc = probe_occlusion_resolve_buffer_desc();
    assert!(desc.usage.contains(BufferUsage::QUERY_RESOLVE));
    assert!(desc.usage.contains(BufferUsage::TRANSFER_DST));
    assert!(desc.usage.contains(BufferUsage::TRANSFER_SRC));
    assert_eq!(desc.memory, MemoryLocation::DeviceLocal);
    // And the readback buffer is a separate one, because WebGPU lets
    // `MAP_READ` combine with `COPY_DST` and nothing else.
    assert_ne!(PROBE_OCCLUSION_RESOLVE_BUFFER, PROBE_OCCLUSION_BUFFER);
    assert_eq!(
        probe_occlusion_buffer_desc().memory,
        MemoryLocation::HostReadback
    );
}

/// The whole occlusion exchange through the exports alone: request, poll, a
/// `ReadbackReady` carrying zeros for every query, and a `QueryResults`
/// carrying the same values the other way. A `cargo test` has no
/// `navigator.gpu`, so the replayer is stood in for by a `ReplyWriter` — which
/// is why this proves the state machine and the browser gate proves the value.
#[test]
fn both_occlusion_reads_reach_their_exports_as_the_values_the_browser_answered() {
    open_device();
    assert_eq!(__crcbl_web_gpu_probe_occlusion(), 1);
    let setup = take_frame();
    // The direct-read ask is the frame's last command, and the poll below is
    // the next command on the channel.
    let values_sequence = 1 + setup.len() as u64;
    let poll_sequence = 2 + setup.len() as u64;

    assert_eq!(__crcbl_web_gpu_probe_occlusion_poll(), 1);
    assert_eq!(__crcbl_web_gpu_probe_occlusion_state(), OCCLUSION_WAITING);
    assert_eq!(
        take_frame(),
        vec![Command::PollReadback {
            readback: PROBE_OCCLUSION_READBACK,
        }]
    );

    let resolved = vec![0u8; PROBE_OCCLUSION_BYTES as usize];
    let values = vec![0u64; PROBE_OCCLUSION_QUERIES as usize];
    let mut replies = ReplyWriter::new();
    replies.readback_ready(poll_sequence, PROBE_OCCLUSION_READBACK, &resolved);
    replies.query_results(values_sequence, PROBE_OCCLUSION_SET, 0, &values);
    deliver(replies.bytes());

    assert_eq!(__crcbl_web_gpu_probe_occlusion_state(), OCCLUSION_READY);
    assert_eq!(occlusion_bytes(), resolved);
    assert_eq!(
        __crcbl_web_gpu_probe_occlusion_values_state(),
        OCCLUSION_VALUES_READY
    );
    assert_eq!(
        occlusion_values().len() as u64,
        PROBE_OCCLUSION_BYTES,
        "one little-endian u64 per query"
    );
    assert!(occlusion_values().iter().all(|byte| *byte == 0));
}

/// **A direct read the replayer could not serve answers an empty list**, and
/// that is the only way `Reply::QueryResults` can say so — so the exports must
/// not report it as a `READY` with values. The state is `READY` and the length
/// is zero, which is what the gate distinguishes.
#[test]
fn an_unservable_direct_read_answers_ready_with_no_values() {
    open_device();
    assert_eq!(__crcbl_web_gpu_probe_occlusion(), 1);
    let values_sequence = 1 + take_frame().len() as u64;

    let mut replies = ReplyWriter::new();
    replies.query_results(values_sequence, PROBE_OCCLUSION_SET, 0, &[]);
    deliver(replies.bytes());

    assert_eq!(
        __crcbl_web_gpu_probe_occlusion_values_state(),
        OCCLUSION_VALUES_READY
    );
    assert_eq!(__crcbl_web_gpu_probe_occlusion_values_len(), 0);
    assert!(occlusion_values().is_empty());
}

/// The MSAA probe's bytes, read the way JS reads them.
fn msaa_bytes() -> Vec<u8> {
    let len = __crcbl_web_gpu_probe_msaa_bytes_len() as usize;
    let ptr = __crcbl_web_gpu_probe_msaa_bytes_ptr();
    if len == 0 {
        return Vec::new();
    }
    assert!(
        !ptr.is_null(),
        "the MSAA probe answered a length with no pointer"
    );
    // SAFETY: `ptr` and `len` are this thread's `Probe::msaa` bytes, which
    // nothing between the two calls above can have moved — neither export
    // allocates.
    let bytes = unsafe { core::slice::from_raw_parts(ptr, len) };
    bytes.to_vec()
}

/// **The clear and the poison are not a channel permutation of each other**,
/// so a path that swapped `r` and `b` on the way out cannot turn "the resolve
/// was dropped" into "the resolve ran". Each colour channel is a mid-tone,
/// away from the `0` and `255` an untouched or saturated one reads as, and the
/// two alphas differ so a resolve that left alpha alone is its own reading.
#[test]
fn the_msaa_clear_and_poison_survive_a_channel_swap() {
    let sorted = |bytes: [u8; 4]| {
        let mut channels = bytes;
        channels.sort_unstable();
        channels
    };
    assert_ne!(
        sorted(PROBE_MSAA_CLEAR_BYTES),
        sorted(PROBE_MSAA_POISON_BYTES)
    );
    assert_ne!(PROBE_MSAA_CLEAR_BYTES[3], PROBE_MSAA_POISON_BYTES[3]);
    for bytes in [PROBE_MSAA_CLEAR_BYTES, PROBE_MSAA_POISON_BYTES] {
        let [r, g, b, _] = bytes;
        assert!(
            r != g && g != b && r != b,
            "the three colour channels differ: {bytes:?}"
        );
        for channel in [r, g, b] {
            assert!(
                channel > 0 && channel < 255,
                "every colour channel is a mid-tone: {bytes:?}"
            );
        }
    }
    // And every channel is far enough from its counterpart that a resolve
    // which wrote one channel and dropped another is visible rather than
    // arguable.
    for (clear, poison) in PROBE_MSAA_CLEAR_BYTES
        .iter()
        .zip(PROBE_MSAA_POISON_BYTES.iter())
    {
        assert!(
            clear.abs_diff(*poison) > 16,
            "{clear} and {poison} are too close to tell apart"
        );
    }
}

/// The clear value the pass carries is the bytes the gate asserts, through
/// the one conversion between them.
#[test]
fn the_msaa_clear_is_the_colour_the_gate_asserts() {
    let clear = probe_msaa_clear_value();
    for (channel, byte) in clear.color.iter().zip(PROBE_MSAA_CLEAR_BYTES) {
        let encoded = (channel * 255.0).round() as u8;
        assert_eq!(encoded, byte, "the clear encodes to the asserted bytes");
    }
}

/// The prime covers the **whole** resolve target with the poison, in the
/// channel order the readback compares in. A prime that covered less would
/// leave the uncovered part undefined, and an undefined byte that happened to
/// equal the clear reads as a resolve that ran.
#[test]
fn the_msaa_prime_is_the_poison_over_the_whole_target() {
    let prime = probe_msaa_prime_bytes();
    assert_eq!(prime.len() as u64, PROBE_MSAA_BYTES);
    assert_eq!(prime.len() as u64, probe_msaa_prime_buffer_desc().size);
    assert_eq!(prime.len() as u64, probe_msaa_buffer_desc().size);
    for texel in prime.as_chunks::<4>().0 {
        assert_eq!(*texel, PROBE_MSAA_POISON_BYTES);
    }
}

/// **A row of the copy is a multiple of 256 bytes, and there is more than one
/// of them.** The first is what `copyBufferToTexture` and
/// `copyTextureToBuffer` both require of a tightly packed copy; the second is
/// what makes a resolve that wrote only row zero fail here.
#[test]
fn the_msaa_copy_rows_are_aligned_and_there_is_more_than_one() {
    assert_eq!((PROBE_MSAA_WIDTH as usize) * 4 % 256, 0);
    const { assert!(PROBE_MSAA_HEIGHT > 1) };
    assert_eq!(
        PROBE_MSAA_BYTES,
        u64::from(PROBE_MSAA_WIDTH) * u64::from(PROBE_MSAA_HEIGHT) * 4
    );
}

/// **Every MSAA handle is generation ten**, a generation past the stencil
/// probe's `9 << 32` and every probe before it: the two images, their two
/// views, the two buffers, the command buffer, the queue and the readback are
/// all live at once and none may land in another probe's slot in the shared
/// page.
#[test]
fn the_msaa_handles_are_a_generation_past_every_other_probe() {
    for bits in [
        PROBE_MSAA_IMAGE.to_bits(),
        PROBE_MSAA_RESOLVE_IMAGE.to_bits(),
        PROBE_MSAA_IMAGE_VIEW.to_bits(),
        PROBE_MSAA_RESOLVE_VIEW.to_bits(),
        PROBE_MSAA_PRIME_BUFFER.to_bits(),
        PROBE_MSAA_BUFFER.to_bits(),
        PROBE_MSAA_COMMAND_BUFFER.to_bits(),
        PROBE_MSAA_QUEUE.to_bits(),
        PROBE_MSAA_READBACK.to_bits(),
    ] {
        assert_eq!(bits >> 32, 10, "every MSAA handle is generation ten");
    }
    // The pairs that share a generation are kept apart by their indices.
    assert_ne!(
        PROBE_MSAA_IMAGE.to_bits(),
        PROBE_MSAA_RESOLVE_IMAGE.to_bits()
    );
    assert_ne!(
        PROBE_MSAA_IMAGE_VIEW.to_bits(),
        PROBE_MSAA_RESOLVE_VIEW.to_bits()
    );
    assert_ne!(
        PROBE_MSAA_PRIME_BUFFER.to_bits(),
        PROBE_MSAA_BUFFER.to_bits()
    );
    // A generation clear of the stencil probe (`9 << 32`), the nearest
    // neighbour.
    assert_ne!(PROBE_MSAA_IMAGE.to_bits(), PROBE_STENCIL_IMAGE.to_bits());
}

/// **The multisampled target is the only multisampled thing, and the resolve
/// target is the only one anything copies.** Both halves are what make the
/// readback mean something: a single-sampled source would make the resolve a
/// no-op the gate could not see, and a multisampled destination is a transfer
/// source WebGPU has no usage bit for.
#[test]
fn the_msaa_source_is_multisampled_and_only_the_resolve_target_is_copied() {
    let source = probe_msaa_image_desc();
    let target = probe_msaa_resolve_image_desc();
    assert_eq!(source.samples, PROBE_MSAA_SAMPLES);
    const { assert!(PROBE_MSAA_SAMPLES > 1) };
    assert_eq!(source.usage, ImageUsage::COLOR_ATTACHMENT);
    assert_eq!(target.samples, 1);
    assert!(target.usage.contains(ImageUsage::COLOR_ATTACHMENT));
    assert!(target.usage.contains(ImageUsage::TRANSFER_DST));
    assert!(target.usage.contains(ImageUsage::TRANSFER_SRC));
    assert_eq!(source.extent, target.extent);
    assert_eq!(source.format, target.format);
    // Both copies name the resolve target, never the multisampled source.
    assert_eq!(probe_msaa_prime_copy().image, PROBE_MSAA_RESOLVE_IMAGE);
    assert_eq!(probe_msaa_copy().image, PROBE_MSAA_RESOLVE_IMAGE);
}

/// The MSAA half: **one export, a whole frame** whose pass has no draws at
/// all and whose one attachment names the primed target as its resolve.
#[test]
fn the_msaa_export_encodes_a_clear_that_resolves_into_the_primed_target() {
    open_device();
    assert_eq!(__crcbl_web_gpu_probe_msaa(), 1);
    let commands = take_frame();
    let names: Vec<&str> = commands.iter().map(Command::name).collect();
    assert_eq!(
        names,
        vec![
            "CreateImage",
            "CreateImageView",
            "CreateImage",
            "CreateImageView",
            "CreateBuffer",
            "CreateBuffer",
            "WriteBuffer",
            "CreateCommandEncoder",
            "CopyBufferToImage",
            "BeginRenderPass",
            "EndRenderPass",
            "CopyImageToBuffer",
            "Finish",
            "Submit",
            "RequestReadback",
        ],
        "the prime lands before the pass, and the pass has no contents"
    );
    // The whole claim of the probe: the pass's one attachment is the
    // multisampled view, and it names the single-sampled one as its resolve.
    let pass = commands
        .iter()
        .find_map(|command| match command {
            Command::BeginRenderPass {
                color_attachments, ..
            } => Some(color_attachments.clone()),
            _ => None,
        })
        .expect("the frame begins a render pass");
    assert_eq!(pass, vec![probe_msaa_color_attachment()]);
    assert_eq!(pass[0].view, PROBE_MSAA_IMAGE_VIEW);
    assert_eq!(pass[0].resolve, Some(PROBE_MSAA_RESOLVE_VIEW));
    // And the prime really carries the poison, rather than an empty write
    // that would leave the target undefined.
    let written = commands
        .iter()
        .find_map(|command| match command {
            Command::WriteBuffer { buffer, data, .. } => Some((*buffer, data.clone())),
            _ => None,
        })
        .expect("the frame writes the prime buffer");
    assert_eq!(written.0, PROBE_MSAA_PRIME_BUFFER);
    assert_eq!(written.1, probe_msaa_prime_bytes());
}

/// An MSAA request before a device opens is refused and encodes nothing.
#[test]
fn an_msaa_request_before_a_device_opens_is_refused_and_encodes_nothing() {
    assert_eq!(__crcbl_web_gpu_probe_msaa(), 0);
    assert_eq!(__crcbl_web_gpu_stream_len(), 0);
    assert_eq!(__crcbl_web_gpu_probe_msaa_state(), MSAA_UNASKED);
    assert_eq!(__crcbl_web_gpu_probe_msaa_samples(), 0);
}

/// **A device below [`PROBE_MSAA_SAMPLES`] leaves the group unexercised, not
/// passed.** Nothing goes on the stream, the state says why, and the sample
/// count the device reported is readable — so the gate can name the number
/// rather than guess at the reason.
#[test]
fn a_device_below_the_probes_sample_count_encodes_nothing_and_says_what_it_reported() {
    grant(&granted("one sample only"));
    assert_eq!(__crcbl_web_gpu_probe_device(), 1);
    assert_eq!(take_frame().len(), 1);
    let mut replies = ReplyWriter::new();
    replies.device(
        1,
        &DeviceCaps {
            features: Features::COMPUTE,
            limits: Limits {
                max_sample_count: 1,
                ..device_caps().limits
            },
        },
    );
    deliver(replies.bytes());
    assert_eq!(__crcbl_web_gpu_probe_device_state(), DEVICE_OPENED);

    assert_eq!(__crcbl_web_gpu_probe_msaa_samples(), 1);
    assert_eq!(__crcbl_web_gpu_probe_msaa(), 0);
    assert_eq!(__crcbl_web_gpu_probe_msaa_state(), MSAA_UNSUPPORTED);
    // And there is nothing to poll for either, so a gate that polls blindly
    // cannot put a command on the stream for a frame that was never encoded.
    assert_eq!(__crcbl_web_gpu_probe_msaa_poll(), 0);
    assert_eq!(
        take_frame(),
        vec![],
        "an unsupported device leaves the stream empty"
    );
}

/// The whole MSAA exchange through the exports alone: request, poll, and a
/// `ReadbackReady` carrying the clear colour for every texel, which reaches
/// the bytes exports. A `cargo test` has no `navigator.gpu`, so the replayer
/// is stood in for by a `ReplyWriter` — which is why this proves the state
/// machine and the browser gate proves the value.
#[test]
fn the_msaa_readback_reaches_the_bytes_exports_as_the_clear_colour() {
    open_device();
    assert_eq!(__crcbl_web_gpu_probe_msaa_samples(), PROBE_MSAA_SAMPLES);
    assert_eq!(__crcbl_web_gpu_probe_msaa(), 1);
    let setup = take_frame();
    let poll_sequence = 2 + setup.len() as u64;
    assert_eq!(__crcbl_web_gpu_probe_msaa_state(), MSAA_REQUESTED);

    assert_eq!(__crcbl_web_gpu_probe_msaa_poll(), 1);
    assert_eq!(__crcbl_web_gpu_probe_msaa_state(), MSAA_WAITING);
    assert_eq!(
        take_frame(),
        vec![Command::PollReadback {
            readback: PROBE_MSAA_READBACK,
        }]
    );

    let mut resolved = Vec::new();
    while (resolved.len() as u64) < PROBE_MSAA_BYTES {
        resolved.extend_from_slice(&PROBE_MSAA_CLEAR_BYTES);
    }
    let mut replies = ReplyWriter::new();
    replies.readback_ready(poll_sequence, PROBE_MSAA_READBACK, &resolved);
    deliver(replies.bytes());

    assert_eq!(__crcbl_web_gpu_probe_msaa_state(), MSAA_READY);
    assert_eq!(msaa_bytes(), resolved);
    assert_eq!(&msaa_bytes()[..4], PROBE_MSAA_CLEAR_BYTES);
}

/// The probe must not take a channel from an engine that has one, because
/// replacing it would strand the frame the shim is part-way through.
#[test]
fn the_probe_refuses_when_another_channel_is_already_installed() {
    let engine = Rc::new(StreamChannel::new());
    assert!(install(&engine));
    assert_eq!(__crcbl_web_gpu_probe_adapters(), 0);
    assert_eq!(__crcbl_web_gpu_probe_state(), PROBE_UNASKED);
}

/// The matrix the last `parity` call left, read the way JS reads it.
fn parity_report() -> String {
    let len = __crcbl_web_gpu_probe_parity_report_len() as usize;
    let ptr = __crcbl_web_gpu_probe_parity_report_ptr();
    assert!(
        !ptr.is_null(),
        "the probe answered a length with no pointer"
    );
    // SAFETY: `ptr` and `len` are this thread's `ParityReport::report`, which
    // nothing between the two calls above can have moved — neither export
    // allocates.
    let bytes = unsafe { core::slice::from_raw_parts(ptr, len) };
    String::from_utf8(bytes.to_vec()).expect("the probe's report is a Rust String")
}

/// The disagreements the last `parity` call left, read the same way.
fn parity_failures() -> String {
    let len = __crcbl_web_gpu_probe_parity_failures_len() as usize;
    let ptr = __crcbl_web_gpu_probe_parity_failures_ptr();
    assert!(
        !ptr.is_null(),
        "the probe answered a length with no pointer"
    );
    // SAFETY: as `parity_report`, on `ParityReport::failures`.
    let bytes = unsafe { core::slice::from_raw_parts(ptr, len) };
    String::from_utf8(bytes.to_vec()).expect("the probe's failures are a Rust String")
}

/// **The report cannot pass by walking nothing**, which is the one way a
/// parity check agrees with every list there is.
///
/// The browser group asserts the same three numbers against a real device;
/// this asserts them through the exports with no browser, so the ABI — six
/// symbols and a `PARITY_*` code — is held here rather than only in a gate
/// that needs a GPU. What it deliberately does **not** assert is the verdict:
/// the answers depend on `DIVERGENCES` and on a real device's features, and
/// a native copy of that comparison would be a second place to update.
#[test]
fn the_parity_report_refuses_before_a_device_and_then_walks_every_capability() {
    // Before a device there is nothing to build a `WebGpuDevice` around, and
    // the counts stay zero rather than reporting an empty agreement.
    assert_eq!(__crcbl_web_gpu_probe_parity(), PARITY_NO_DEVICE);
    assert_eq!(__crcbl_web_gpu_probe_parity_checked(), 0);
    assert_eq!(__crcbl_web_gpu_probe_parity_held(), 0);

    open_device();
    let state = __crcbl_web_gpu_probe_parity();
    assert!(
        state == PARITY_MATCHED || state == PARITY_MISMATCHED,
        "a device has opened, so the report must have run; got {state}"
    );
    let checked = __crcbl_web_gpu_probe_parity_checked() as usize;
    assert_eq!(
        checked,
        Capability::ALL.len(),
        "the report walked {checked} of {} capabilities",
        Capability::ALL.len()
    );

    // Every capability is named once, and every verdict is one of the five
    // tokens — a token this test does not know about is a verdict the report
    // learnt to print and nothing learnt to read.
    let report = parity_report();
    let tokens: Vec<&str> = report.split(' ').collect();
    assert_eq!(tokens.len(), checked, "{report}");
    for capability in Capability::ALL {
        assert!(
            tokens
                .iter()
                .any(|token| token.starts_with(&format!("{}=", capability.name()))),
            "{capability} is missing from the matrix: {report}"
        );
    }
    for token in &tokens {
        let (_, verdict) = token.split_once('=').expect("every token is name=verdict");
        assert!(
            matches!(
                verdict,
                "yes"
                    | "yes:STALE-ROW"
                    | "no:reviewed"
                    | "no:UNREVIEWED"
                    | "no:FALSE-DEVICE-GATE"
                    | "unprovable-here"
            ),
            "unknown verdict token {token:?} in {report}"
        );
    }

    // `held` is the settled count, and it is what stops an all-`unprovable`
    // run reading as a pass. This device reports only `Features::COMPUTE`, so
    // the two feature-gated capabilities are unprovable and the rest are not.
    let held = __crcbl_web_gpu_probe_parity_held() as usize;
    let unprovable = tokens
        .iter()
        .filter(|token| token.ends_with("=unprovable-here"))
        .count();
    assert_eq!(held, checked - unprovable, "{report}");
    assert!(
        held > 0,
        "nothing was settled, so the report asserted nothing"
    );

    // The failures text and the verdict agree — one of them alone would let a
    // mismatch print as a pass, or a pass print a message.
    let failures = parity_failures();
    assert_eq!(
        failures.is_empty(),
        state == PARITY_MATCHED,
        "state {state} against failures {failures:?}"
    );
}

// -----------------------------------------------------------------------
// Every readback probe's failure arm
// -----------------------------------------------------------------------
//
// `absorb` is a pure function over `&[(u64, Reply)]`, so a browser refusing
// a map is an ordinary unit test here: no device, no canvas, no wasm. Three
// questions per probe, and the middle one is the one that matters —
// **every probe reads the same drained buffer**, so a probe that absorbed a
// failure naming another probe's sequence would report the wrong thing
// broken, and a copy-paste slip across so many near-identical arms is
// exactly how that happens.

/// A `ReadbackFailed` naming the poll's sequence ends the readback probe in
/// `Failed` carrying the browser's words, instead of dropping it back to
/// `Pending` for the gate's deadline to diagnose as a timeout.
#[test]
fn a_readback_failure_for_the_readback_poll_carries_its_reason_into_failed() {
    let mut probe = ReadbackState::Waiting { sequence: 7 };
    let advanced = probe.absorb(&[(
        7,
        Reply::ReadbackFailed {
            readback: PROBE_READBACK,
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

/// A `ReadbackFailed` naming **another** probe's sequence leaves the readback
/// probe waiting: one channel carries every probe's replies, so absorbing a
/// failure that is not its own would report the wrong probe as broken.
#[test]
fn a_readback_probe_ignores_a_readback_failure_for_another_sequence() {
    let mut probe = ReadbackState::Waiting { sequence: 7 };
    let advanced = probe.absorb(&[(
        8,
        Reply::ReadbackFailed {
            readback: PROBE_READBACK,
            reason: "AbortError: Failed to execute 'mapAsync': the buffer was destroyed".to_owned(),
        },
    )]);
    assert!(!advanced);
    assert_eq!(probe, ReadbackState::Waiting { sequence: 7 });
}

/// A `ReadbackPending` for the poll's sequence still drops the readback probe
/// back to `Pending`, so the next frame polls again — the arm the failure
/// arm was added above.
#[test]
fn a_readback_pending_reply_drops_the_readback_back_to_pending() {
    let mut probe = ReadbackState::Waiting { sequence: 7 };
    let advanced = probe.absorb(&[(
        7,
        Reply::ReadbackPending {
            readback: PROBE_READBACK,
        },
    )]);
    assert!(advanced);
    assert_eq!(probe, ReadbackState::Pending);
}

/// A `ReadbackFailed` naming the poll's sequence ends the draw probe in
/// `Failed` carrying the browser's words, instead of dropping it back to
/// `Pending` for the gate's deadline to diagnose as a timeout.
#[test]
fn a_readback_failure_for_the_draw_poll_carries_its_reason_into_failed() {
    let mut probe = ReadbackState::Waiting { sequence: 7 };
    let advanced = probe.absorb(&[(
        7,
        Reply::ReadbackFailed {
            readback: PROBE_DRAW_READBACK,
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

/// A `ReadbackFailed` naming **another** probe's sequence leaves the draw
/// probe waiting: one channel carries every probe's replies, so absorbing a
/// failure that is not its own would report the wrong probe as broken.
#[test]
fn a_draw_probe_ignores_a_readback_failure_for_another_sequence() {
    let mut probe = ReadbackState::Waiting { sequence: 7 };
    let advanced = probe.absorb(&[(
        8,
        Reply::ReadbackFailed {
            readback: PROBE_DRAW_READBACK,
            reason: "AbortError: Failed to execute 'mapAsync': the buffer was destroyed".to_owned(),
        },
    )]);
    assert!(!advanced);
    assert_eq!(probe, ReadbackState::Waiting { sequence: 7 });
}

/// A `ReadbackFailed` naming the poll's sequence ends the dispatch probe in
/// `Failed` carrying the browser's words, instead of dropping it back to
/// `Pending` for the gate's deadline to diagnose as a timeout.
#[test]
fn a_readback_failure_for_the_dispatch_poll_carries_its_reason_into_failed() {
    let mut probe = ReadbackState::Waiting { sequence: 7 };
    let advanced = probe.absorb(&[(
        7,
        Reply::ReadbackFailed {
            readback: PROBE_DISPATCH_READBACK,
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

/// A `ReadbackFailed` naming **another** probe's sequence leaves the dispatch
/// probe waiting: one channel carries every probe's replies, so absorbing a
/// failure that is not its own would report the wrong probe as broken.
#[test]
fn a_dispatch_probe_ignores_a_readback_failure_for_another_sequence() {
    let mut probe = ReadbackState::Waiting { sequence: 7 };
    let advanced = probe.absorb(&[(
        8,
        Reply::ReadbackFailed {
            readback: PROBE_DISPATCH_READBACK,
            reason: "AbortError: Failed to execute 'mapAsync': the buffer was destroyed".to_owned(),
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

/// A `ReadbackFailed` naming the poll's sequence ends the copy chain probe in
/// `Failed` carrying the browser's words, instead of dropping it back to
/// `Pending` for the gate's deadline to diagnose as a timeout.
#[test]
fn a_readback_failure_for_the_copychain_poll_carries_its_reason_into_failed() {
    let mut probe = ReadbackState::Waiting { sequence: 7 };
    let advanced = probe.absorb(&[(
        7,
        Reply::ReadbackFailed {
            readback: PROBE_COPYCHAIN_READBACK,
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
            readback: PROBE_COPYCHAIN_READBACK,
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
            readback: PROBE_COPYCHAIN_READBACK,
        },
    )]);
    assert!(advanced);
    assert_eq!(probe, ReadbackState::Pending);
}

/// A `ReadbackFailed` naming the poll's sequence ends the fill probe in
/// `Failed` carrying the browser's words, instead of dropping it back to
/// `Pending` for the gate's deadline to diagnose as a timeout.
#[test]
fn a_readback_failure_for_the_fill_poll_carries_its_reason_into_failed() {
    let mut probe = ReadbackState::Waiting { sequence: 7 };
    let advanced = probe.absorb(&[(
        7,
        Reply::ReadbackFailed {
            readback: PROBE_FILL_READBACK,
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

/// A `ReadbackFailed` naming **another** probe's sequence leaves the fill
/// probe waiting: one channel carries every probe's replies, so absorbing a
/// failure that is not its own would report the wrong probe as broken.
#[test]
fn a_fill_probe_ignores_a_readback_failure_for_another_sequence() {
    let mut probe = ReadbackState::Waiting { sequence: 7 };
    let advanced = probe.absorb(&[(
        8,
        Reply::ReadbackFailed {
            readback: PROBE_FILL_READBACK,
            reason: "AbortError: Failed to execute 'mapAsync': the buffer was destroyed".to_owned(),
        },
    )]);
    assert!(!advanced);
    assert_eq!(probe, ReadbackState::Waiting { sequence: 7 });
}

/// A `ReadbackPending` for the poll's sequence still drops the fill probe
/// back to `Pending`, so the next frame polls again — the arm the failure
/// arm was added above.
#[test]
fn a_readback_pending_reply_drops_the_fill_back_to_pending() {
    let mut probe = ReadbackState::Waiting { sequence: 7 };
    let advanced = probe.absorb(&[(
        7,
        Reply::ReadbackPending {
            readback: PROBE_FILL_READBACK,
        },
    )]);
    assert!(advanced);
    assert_eq!(probe, ReadbackState::Pending);
}

/// A `ReadbackFailed` naming the poll's sequence ends the present probe in
/// `Failed` carrying the browser's words, instead of dropping it back to
/// `Pending` for the gate's deadline to diagnose as a timeout.
#[test]
fn a_readback_failure_for_the_present_poll_carries_its_reason_into_failed() {
    let mut probe = ReadbackState::Waiting { sequence: 7 };
    let advanced = probe.absorb(&[(
        7,
        Reply::ReadbackFailed {
            readback: PROBE_PRESENT_READBACK,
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

/// A `ReadbackFailed` naming **another** probe's sequence leaves the present
/// probe waiting: one channel carries every probe's replies, so absorbing a
/// failure that is not its own would report the wrong probe as broken.
#[test]
fn a_present_probe_ignores_a_readback_failure_for_another_sequence() {
    let mut probe = ReadbackState::Waiting { sequence: 7 };
    let advanced = probe.absorb(&[(
        8,
        Reply::ReadbackFailed {
            readback: PROBE_PRESENT_READBACK,
            reason: "AbortError: Failed to execute 'mapAsync': the buffer was destroyed".to_owned(),
        },
    )]);
    assert!(!advanced);
    assert_eq!(probe, ReadbackState::Waiting { sequence: 7 });
}

/// A `ReadbackFailed` naming the poll's sequence ends the reconfigure probe in
/// `Failed` carrying the browser's words, instead of dropping it back to
/// `Pending` for the gate's deadline to diagnose as a timeout.
#[test]
fn a_readback_failure_for_the_reconfigure_poll_carries_its_reason_into_failed() {
    let mut probe = ReadbackState::Waiting { sequence: 7 };
    let advanced = probe.absorb(&[(
        7,
        Reply::ReadbackFailed {
            readback: PROBE_RECONFIG_READBACK,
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

/// A `ReadbackFailed` naming **another** probe's sequence leaves the reconfigure
/// probe waiting: one channel carries every probe's replies, so absorbing a
/// failure that is not its own would report the wrong probe as broken.
#[test]
fn a_reconfigure_probe_ignores_a_readback_failure_for_another_sequence() {
    let mut probe = ReadbackState::Waiting { sequence: 7 };
    let advanced = probe.absorb(&[(
        8,
        Reply::ReadbackFailed {
            readback: PROBE_RECONFIG_READBACK,
            reason: "AbortError: Failed to execute 'mapAsync': the buffer was destroyed".to_owned(),
        },
    )]);
    assert!(!advanced);
    assert_eq!(probe, ReadbackState::Waiting { sequence: 7 });
}

/// A `ReadbackFailed` naming the poll's sequence ends the indirect draw probe in
/// `Failed` carrying the browser's words, instead of dropping it back to
/// `Pending` for the gate's deadline to diagnose as a timeout.
#[test]
fn a_readback_failure_for_the_indirect_poll_carries_its_reason_into_failed() {
    let mut probe = ReadbackState::Waiting { sequence: 7 };
    let advanced = probe.absorb(&[(
        7,
        Reply::ReadbackFailed {
            readback: PROBE_INDIRECT_READBACK,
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

/// A `ReadbackFailed` naming **another** probe's sequence leaves the indirect draw
/// probe waiting: one channel carries every probe's replies, so absorbing a
/// failure that is not its own would report the wrong probe as broken.
#[test]
fn a_indirect_probe_ignores_a_readback_failure_for_another_sequence() {
    let mut probe = ReadbackState::Waiting { sequence: 7 };
    let advanced = probe.absorb(&[(
        8,
        Reply::ReadbackFailed {
            readback: PROBE_INDIRECT_READBACK,
            reason: "AbortError: Failed to execute 'mapAsync': the buffer was destroyed".to_owned(),
        },
    )]);
    assert!(!advanced);
    assert_eq!(probe, ReadbackState::Waiting { sequence: 7 });
}

/// A `ReadbackFailed` naming the poll's sequence ends the depth probe in
/// `Failed` carrying the browser's words, instead of dropping it back to
/// `Pending` for the gate's deadline to diagnose as a timeout.
#[test]
fn a_readback_failure_for_the_depth_poll_carries_its_reason_into_failed() {
    let mut probe = ReadbackState::Waiting { sequence: 7 };
    let advanced = probe.absorb(&[(
        7,
        Reply::ReadbackFailed {
            readback: PROBE_DEPTH_READBACK,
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

/// A `ReadbackFailed` naming **another** probe's sequence leaves the depth
/// probe waiting: one channel carries every probe's replies, so absorbing a
/// failure that is not its own would report the wrong probe as broken.
#[test]
fn a_depth_probe_ignores_a_readback_failure_for_another_sequence() {
    let mut probe = ReadbackState::Waiting { sequence: 7 };
    let advanced = probe.absorb(&[(
        8,
        Reply::ReadbackFailed {
            readback: PROBE_DEPTH_READBACK,
            reason: "AbortError: Failed to execute 'mapAsync': the buffer was destroyed".to_owned(),
        },
    )]);
    assert!(!advanced);
    assert_eq!(probe, ReadbackState::Waiting { sequence: 7 });
}

/// A `ReadbackPending` for the poll's sequence still drops the depth probe
/// back to `Pending`, so the next frame polls again — the arm the failure
/// arm was added above.
#[test]
fn a_readback_pending_reply_drops_the_depth_back_to_pending() {
    let mut probe = ReadbackState::Waiting { sequence: 7 };
    let advanced = probe.absorb(&[(
        7,
        Reply::ReadbackPending {
            readback: PROBE_DEPTH_READBACK,
        },
    )]);
    assert!(advanced);
    assert_eq!(probe, ReadbackState::Pending);
}

/// A `ReadbackFailed` naming the poll's sequence ends the stencil probe in
/// `Failed` carrying the browser's words, instead of dropping it back to
/// `Pending` for the gate's deadline to diagnose as a timeout.
#[test]
fn a_readback_failure_for_the_stencil_poll_carries_its_reason_into_failed() {
    let mut probe = ReadbackState::Waiting { sequence: 7 };
    let advanced = probe.absorb(&[(
        7,
        Reply::ReadbackFailed {
            readback: PROBE_STENCIL_READBACK,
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

/// A `ReadbackFailed` naming **another** probe's sequence leaves the stencil
/// probe waiting: one channel carries every probe's replies, so absorbing a
/// failure that is not its own would report the wrong probe as broken.
#[test]
fn a_stencil_probe_ignores_a_readback_failure_for_another_sequence() {
    let mut probe = ReadbackState::Waiting { sequence: 7 };
    let advanced = probe.absorb(&[(
        8,
        Reply::ReadbackFailed {
            readback: PROBE_STENCIL_READBACK,
            reason: "AbortError: Failed to execute 'mapAsync': the buffer was destroyed".to_owned(),
        },
    )]);
    assert!(!advanced);
    assert_eq!(probe, ReadbackState::Waiting { sequence: 7 });
}

/// A `ReadbackPending` for the poll's sequence still drops the stencil probe
/// back to `Pending`, so the next frame polls again — the arm the failure
/// arm was added above.
#[test]
fn a_readback_pending_reply_drops_the_stencil_back_to_pending() {
    let mut probe = ReadbackState::Waiting { sequence: 7 };
    let advanced = probe.absorb(&[(
        7,
        Reply::ReadbackPending {
            readback: PROBE_STENCIL_READBACK,
        },
    )]);
    assert!(advanced);
    assert_eq!(probe, ReadbackState::Pending);
}

/// A `ReadbackFailed` naming the poll's sequence ends the MSAA probe in
/// `Failed` carrying the browser's words, instead of dropping it back to
/// `Pending` for the gate's deadline to diagnose as a timeout.
#[test]
fn a_readback_failure_for_the_msaa_poll_carries_its_reason_into_failed() {
    let mut probe = GatedReadbackState::Active(ReadbackState::Waiting { sequence: 7 });
    let advanced = probe.absorb(&[(
        7,
        Reply::ReadbackFailed {
            readback: PROBE_MSAA_READBACK,
            reason: "AbortError: Failed to execute 'mapAsync': the buffer was destroyed".to_owned(),
        },
    )]);
    assert!(advanced);
    assert_eq!(
        probe,
        GatedReadbackState::Active(ReadbackState::Failed {
            reason: "AbortError: Failed to execute 'mapAsync': the buffer was destroyed".to_owned(),
        })
    );
}

/// A `ReadbackFailed` naming **another** probe's sequence leaves the MSAA
/// probe waiting: one channel carries every probe's replies, so absorbing a
/// failure that is not its own would report the wrong probe as broken.
#[test]
fn a_msaa_probe_ignores_a_readback_failure_for_another_sequence() {
    let mut probe = GatedReadbackState::Active(ReadbackState::Waiting { sequence: 7 });
    let advanced = probe.absorb(&[(
        8,
        Reply::ReadbackFailed {
            readback: PROBE_MSAA_READBACK,
            reason: "AbortError: Failed to execute 'mapAsync': the buffer was destroyed".to_owned(),
        },
    )]);
    assert!(!advanced);
    assert_eq!(
        probe,
        GatedReadbackState::Active(ReadbackState::Waiting { sequence: 7 })
    );
}

/// A `ReadbackPending` for the poll's sequence still drops the MSAA probe
/// back to `Pending`, so the next frame polls again — the arm the failure
/// arm was added above.
#[test]
fn a_readback_pending_reply_drops_the_msaa_back_to_pending() {
    let mut probe = GatedReadbackState::Active(ReadbackState::Waiting { sequence: 7 });
    let advanced = probe.absorb(&[(
        7,
        Reply::ReadbackPending {
            readback: PROBE_MSAA_READBACK,
        },
    )]);
    assert!(advanced);
    assert_eq!(probe, GatedReadbackState::Active(ReadbackState::Pending));
}

/// A `ReadbackFailed` naming the poll's sequence ends the occlusion probe in
/// `Failed` carrying the browser's words, instead of dropping it back to
/// `Pending` for the gate's deadline to diagnose as a timeout.
#[test]
fn a_readback_failure_for_the_occlusion_poll_carries_its_reason_into_failed() {
    let mut probe = ReadbackState::Waiting { sequence: 7 };
    let advanced = probe.absorb(&[(
        7,
        Reply::ReadbackFailed {
            readback: PROBE_OCCLUSION_READBACK,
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

/// A `ReadbackFailed` naming **another** probe's sequence leaves the occlusion
/// probe waiting: one channel carries every probe's replies, so absorbing a
/// failure that is not its own would report the wrong probe as broken.
#[test]
fn a_occlusion_probe_ignores_a_readback_failure_for_another_sequence() {
    let mut probe = ReadbackState::Waiting { sequence: 7 };
    let advanced = probe.absorb(&[(
        8,
        Reply::ReadbackFailed {
            readback: PROBE_OCCLUSION_READBACK,
            reason: "AbortError: Failed to execute 'mapAsync': the buffer was destroyed".to_owned(),
        },
    )]);
    assert!(!advanced);
    assert_eq!(probe, ReadbackState::Waiting { sequence: 7 });
}

/// A `ReadbackPending` for the poll's sequence still drops the occlusion probe
/// back to `Pending`, so the next frame polls again — the arm the failure
/// arm was added above.
#[test]
fn a_readback_pending_reply_drops_the_occlusion_back_to_pending() {
    let mut probe = ReadbackState::Waiting { sequence: 7 };
    let advanced = probe.absorb(&[(
        7,
        Reply::ReadbackPending {
            readback: PROBE_OCCLUSION_READBACK,
        },
    )]);
    assert!(advanced);
    assert_eq!(probe, ReadbackState::Pending);
}

// -----------------------------------------------------------------------
// The failure arm's other half: the state code and the reason exports
// -----------------------------------------------------------------------
//
// The `absorb` tests above prove the enum reaches `Failed`. These prove the
// ABI does: `Failed` is a state code JS can branch on and a reason JS can
// print, and without both halves the browser's words stop at the enum.

/// One probe's reason, read through its two exports the way JS reads it —
/// [`device_reason`]'s shape, taken as a pair of exports so every readback
/// probe shares it instead of repeating it once per probe.
fn export_reason(ptr: extern "C" fn() -> *const u8, len: extern "C" fn() -> u32) -> String {
    let len = len() as usize;
    let ptr = ptr();
    if len == 0 {
        return String::new();
    }
    assert!(!ptr.is_null(), "a probe answered a length with no pointer");
    // SAFETY: `ptr` and `len` are this thread's reason `String`, which
    // nothing between the two calls above can have moved — neither export
    // allocates.
    let bytes = unsafe { core::slice::from_raw_parts(ptr, len) };
    String::from_utf8(bytes.to_vec()).expect("the probe's reason is a Rust String")
}

/// The readback probe's `Failed` reaches the ABI: the state export answers
/// [`READBACK_FAILED`] and the reason exports carry the browser's own words.
#[test]
fn the_readback_failure_reaches_the_state_and_reason_exports() {
    PROBE.with(|probe| {
        probe.borrow_mut().readback = ReadbackState::Failed {
            reason: "AbortError: Failed to execute 'mapAsync': the buffer was destroyed".to_owned(),
        };
    });
    assert_eq!(__crcbl_web_gpu_probe_readback_state(), READBACK_FAILED);
    assert_eq!(
        export_reason(
            __crcbl_web_gpu_probe_readback_reason_ptr,
            __crcbl_web_gpu_probe_readback_reason_len,
        ),
        "AbortError: Failed to execute 'mapAsync': the buffer was destroyed"
    );
}

/// The draw probe's `Failed` reaches the ABI: the state export answers
/// [`DRAW_FAILED`] and the reason exports carry the browser's own words.
#[test]
fn the_draw_failure_reaches_the_state_and_reason_exports() {
    PROBE.with(|probe| {
        probe.borrow_mut().draw = ReadbackState::Failed {
            reason: "AbortError: Failed to execute 'mapAsync': the buffer was destroyed".to_owned(),
        };
    });
    assert_eq!(__crcbl_web_gpu_probe_draw_state(), DRAW_FAILED);
    assert_eq!(
        export_reason(
            __crcbl_web_gpu_probe_draw_reason_ptr,
            __crcbl_web_gpu_probe_draw_reason_len,
        ),
        "AbortError: Failed to execute 'mapAsync': the buffer was destroyed"
    );
}

/// The dispatch probe's `Failed` reaches the ABI: the state export answers
/// [`COMPUTE_FAILED`] and the reason exports carry the browser's own words.
#[test]
fn the_dispatch_failure_reaches_the_state_and_reason_exports() {
    PROBE.with(|probe| {
        probe.borrow_mut().compute = ReadbackState::Failed {
            reason: "AbortError: Failed to execute 'mapAsync': the buffer was destroyed".to_owned(),
        };
    });
    assert_eq!(__crcbl_web_gpu_probe_compute_state(), COMPUTE_FAILED);
    assert_eq!(
        export_reason(
            __crcbl_web_gpu_probe_compute_reason_ptr,
            __crcbl_web_gpu_probe_compute_reason_len,
        ),
        "AbortError: Failed to execute 'mapAsync': the buffer was destroyed"
    );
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

/// The copy chain probe's `Failed` reaches the ABI: the state export answers
/// [`COPYCHAIN_FAILED`] and the reason exports carry the browser's own words.
#[test]
fn the_copychain_failure_reaches_the_state_and_reason_exports() {
    PROBE.with(|probe| {
        probe.borrow_mut().copychain = ReadbackState::Failed {
            reason: "AbortError: Failed to execute 'mapAsync': the buffer was destroyed".to_owned(),
        };
    });
    assert_eq!(__crcbl_web_gpu_probe_copychain_state(), COPYCHAIN_FAILED);
    assert_eq!(
        export_reason(
            __crcbl_web_gpu_probe_copychain_reason_ptr,
            __crcbl_web_gpu_probe_copychain_reason_len,
        ),
        "AbortError: Failed to execute 'mapAsync': the buffer was destroyed"
    );
}

/// The fill probe's `Failed` reaches the ABI: the state export answers
/// [`FILL_FAILED`] and the reason exports carry the browser's own words.
#[test]
fn the_fill_failure_reaches_the_state_and_reason_exports() {
    PROBE.with(|probe| {
        probe.borrow_mut().fill = ReadbackState::Failed {
            reason: "AbortError: Failed to execute 'mapAsync': the buffer was destroyed".to_owned(),
        };
    });
    assert_eq!(__crcbl_web_gpu_probe_fill_state(), FILL_FAILED);
    assert_eq!(
        export_reason(
            __crcbl_web_gpu_probe_fill_reason_ptr,
            __crcbl_web_gpu_probe_fill_reason_len,
        ),
        "AbortError: Failed to execute 'mapAsync': the buffer was destroyed"
    );
}

/// The present probe's `Failed` reaches the ABI: the state export answers
/// [`PRESENT_FAILED`] and the reason exports carry the browser's own words.
#[test]
fn the_present_failure_reaches_the_state_and_reason_exports() {
    PROBE.with(|probe| {
        probe.borrow_mut().present = ReadbackState::Failed {
            reason: "AbortError: Failed to execute 'mapAsync': the buffer was destroyed".to_owned(),
        };
    });
    assert_eq!(__crcbl_web_gpu_probe_present_state(), PRESENT_FAILED);
    assert_eq!(
        export_reason(
            __crcbl_web_gpu_probe_present_reason_ptr,
            __crcbl_web_gpu_probe_present_reason_len,
        ),
        "AbortError: Failed to execute 'mapAsync': the buffer was destroyed"
    );
}

/// The reconfigure probe's `Failed` reaches the ABI: the state export answers
/// [`RECONFIG_FAILED`] and the reason exports carry the browser's own words.
#[test]
fn the_reconfigure_failure_reaches_the_state_and_reason_exports() {
    PROBE.with(|probe| {
        probe.borrow_mut().reconfig = ReadbackState::Failed {
            reason: "AbortError: Failed to execute 'mapAsync': the buffer was destroyed".to_owned(),
        };
    });
    assert_eq!(__crcbl_web_gpu_probe_reconfigure_state(), RECONFIG_FAILED);
    assert_eq!(
        export_reason(
            __crcbl_web_gpu_probe_reconfigure_reason_ptr,
            __crcbl_web_gpu_probe_reconfigure_reason_len,
        ),
        "AbortError: Failed to execute 'mapAsync': the buffer was destroyed"
    );
}

/// The indirect draw probe's `Failed` reaches the ABI: the state export answers
/// [`INDIRECT_FAILED`] and the reason exports carry the browser's own words.
#[test]
fn the_indirect_failure_reaches_the_state_and_reason_exports() {
    PROBE.with(|probe| {
        probe.borrow_mut().indirect = ReadbackState::Failed {
            reason: "AbortError: Failed to execute 'mapAsync': the buffer was destroyed".to_owned(),
        };
    });
    assert_eq!(__crcbl_web_gpu_probe_indirect_state(), INDIRECT_FAILED);
    assert_eq!(
        export_reason(
            __crcbl_web_gpu_probe_indirect_reason_ptr,
            __crcbl_web_gpu_probe_indirect_reason_len,
        ),
        "AbortError: Failed to execute 'mapAsync': the buffer was destroyed"
    );
}

/// The depth probe's `Failed` reaches the ABI: the state export answers
/// [`DEPTH_FAILED`] and the reason exports carry the browser's own words.
#[test]
fn the_depth_failure_reaches_the_state_and_reason_exports() {
    PROBE.with(|probe| {
        probe.borrow_mut().depth = ReadbackState::Failed {
            reason: "AbortError: Failed to execute 'mapAsync': the buffer was destroyed".to_owned(),
        };
    });
    assert_eq!(__crcbl_web_gpu_probe_depth_state(), DEPTH_FAILED);
    assert_eq!(
        export_reason(
            __crcbl_web_gpu_probe_depth_reason_ptr,
            __crcbl_web_gpu_probe_depth_reason_len,
        ),
        "AbortError: Failed to execute 'mapAsync': the buffer was destroyed"
    );
}

/// The stencil probe's `Failed` reaches the ABI: the state export answers
/// [`STENCIL_FAILED`] and the reason exports carry the browser's own words.
#[test]
fn the_stencil_failure_reaches_the_state_and_reason_exports() {
    PROBE.with(|probe| {
        probe.borrow_mut().stencil = ReadbackState::Failed {
            reason: "AbortError: Failed to execute 'mapAsync': the buffer was destroyed".to_owned(),
        };
    });
    assert_eq!(__crcbl_web_gpu_probe_stencil_state(), STENCIL_FAILED);
    assert_eq!(
        export_reason(
            __crcbl_web_gpu_probe_stencil_reason_ptr,
            __crcbl_web_gpu_probe_stencil_reason_len,
        ),
        "AbortError: Failed to execute 'mapAsync': the buffer was destroyed"
    );
}

/// The MSAA probe's `Failed` reaches the ABI: the state export answers
/// [`MSAA_FAILED`] and the reason exports carry the browser's own words.
#[test]
fn the_msaa_failure_reaches_the_state_and_reason_exports() {
    PROBE.with(|probe| {
        probe.borrow_mut().msaa = GatedReadbackState::Active(ReadbackState::Failed {
            reason: "AbortError: Failed to execute 'mapAsync': the buffer was destroyed".to_owned(),
        });
    });
    assert_eq!(__crcbl_web_gpu_probe_msaa_state(), MSAA_FAILED);
    assert_eq!(
        export_reason(
            __crcbl_web_gpu_probe_msaa_reason_ptr,
            __crcbl_web_gpu_probe_msaa_reason_len,
        ),
        "AbortError: Failed to execute 'mapAsync': the buffer was destroyed"
    );
}

/// The occlusion probe's `Failed` reaches the ABI: the state export answers
/// [`OCCLUSION_FAILED`] and the reason exports carry the browser's own words.
#[test]
fn the_occlusion_failure_reaches_the_state_and_reason_exports() {
    PROBE.with(|probe| {
        probe.borrow_mut().occlusion = ReadbackState::Failed {
            reason: "AbortError: Failed to execute 'mapAsync': the buffer was destroyed".to_owned(),
        };
    });
    assert_eq!(__crcbl_web_gpu_probe_occlusion_state(), OCCLUSION_FAILED);
    assert_eq!(
        export_reason(
            __crcbl_web_gpu_probe_occlusion_reason_ptr,
            __crcbl_web_gpu_probe_occlusion_reason_len,
        ),
        "AbortError: Failed to execute 'mapAsync': the buffer was destroyed"
    );
}

/// **The shader paints the colour the gate calls "the triangle rasterised".**
#[test]
fn the_clamp_wgsl_paints_the_colour_the_gate_asserts() {
    let colour = wgsl_colour(PROBE_CLAMP_DRAW_BYTES);
    assert!(
        PROBE_CLAMP_WGSL.contains(&colour),
        "the WGSL's fragment colour is the byte the readback is compared against: \
         {PROBE_CLAMP_WGSL}"
    );
}

/// **The triangle the shader emits is outside the depth range, and it is
/// outside it by the number the constant names.**
///
/// The whole probe rests on this: a `z` inside `0..=1` rasterises under both
/// pipelines, the two blocks come back identical, and a gate reading the
/// clamped one alone would call that a pass. `w` is matched with it because a
/// perspective divide by anything else would move the depth somewhere the
/// constant no longer describes.
#[test]
fn the_clamp_wgsl_puts_the_triangle_past_the_far_plane() {
    // WebGPU's far plane is 1.0, so the fixture depth has to be past it.
    const { assert!(PROBE_CLAMP_NDC_DEPTH > 1.0) };
    let emitted = format!("{PROBE_CLAMP_NDC_DEPTH:.1}, 1.0)");
    assert!(
        PROBE_CLAMP_WGSL.contains(&emitted),
        "the WGSL emits the fixture depth with w at 1.0, so clip space is NDC: \
         {PROBE_CLAMP_WGSL}"
    );
}

/// **The two colours are not a channel permutation of each other and their
/// alphas differ**, so a path that swapped `r` and `b` on the way out cannot
/// turn "clipped" into "rasterised". Each colour channel is a mid-tone, away
/// from the `0` and `255` an untouched or saturated one reads as.
#[test]
fn the_two_clamp_colours_survive_a_channel_swap() {
    let sorted = |bytes: [u8; 4]| {
        let mut rgb = [bytes[0], bytes[1], bytes[2]];
        rgb.sort_unstable();
        rgb
    };
    assert_ne!(
        sorted(PROBE_CLAMP_CLEAR_BYTES),
        sorted(PROBE_CLAMP_DRAW_BYTES)
    );
    assert_ne!(PROBE_CLAMP_CLEAR_BYTES[3], PROBE_CLAMP_DRAW_BYTES[3]);
    for bytes in [PROBE_CLAMP_CLEAR_BYTES, PROBE_CLAMP_DRAW_BYTES] {
        for channel in &bytes[..3] {
            assert!(
                *channel > 0 && *channel < 255,
                "every colour channel is a mid-tone: {bytes:?}"
            );
        }
    }
}

/// **The clear the passes load with is the clipped-reading byte for byte**,
/// so a texel the draw did not reach reads back as the value the gate calls
/// "clipped" rather than as something near it.
#[test]
fn the_clamp_clear_is_the_colour_the_gate_asserts() {
    let clear = probe_clamp_clear_value();
    for (channel, byte) in clear.color.iter().zip(PROBE_CLAMP_CLEAR_BYTES) {
        let encoded = (channel * 255.0).round() as u8;
        assert_eq!(
            encoded, byte,
            "the clear encodes to the clipped-reading bytes"
        );
    }
}

/// **The two pipelines differ in `depth_clamp` and in nothing else but their
/// labels**, which is what makes the pair of readings a comparison rather
/// than two unrelated draws.
///
/// Checked by flipping the flag back and comparing the whole descriptor: a
/// field that quietly diverged — a different blend, a different topology, a
/// depth-stencil state on one side — would give the two targets a second
/// reason to disagree, and the gate would read it as depth clamping.
#[test]
fn the_two_clamp_pipelines_differ_in_depth_clamp_and_nothing_else() {
    let mut clamped = probe_clamp_clamped_pipeline_desc();
    let clipped = probe_clamp_clipped_pipeline_desc();
    assert!(clamped.primitive.depth_clamp, "the clamped one sets it");
    assert!(!clipped.primitive.depth_clamp, "the control does not");
    assert_ne!(clamped.label, clipped.label, "each says which it is");
    clamped.primitive.depth_clamp = false;
    clamped.label = clipped.label;
    assert_eq!(
        clamped, clipped,
        "the flag is the only difference between the two pipelines"
    );
    // And neither has a depth attachment to give a fragment a second way to
    // disappear.
    assert_eq!(clipped.depth_stencil, None);
}

/// **Every depth-clamp handle is generation fourteen**, a generation past the
/// indirect-dispatch probe's `13 << 32` and every probe before it: the two
/// images, their two views, the buffer, the module, the layout, the two
/// pipelines, the command buffer, the queue and the readback are all live at
/// once and none may land in another probe's slot in the shared page.
#[test]
fn the_clamp_handles_are_a_generation_past_every_other_probe() {
    for bits in [
        PROBE_CLAMP_CLAMPED_IMAGE.to_bits(),
        PROBE_CLAMP_CLIPPED_IMAGE.to_bits(),
        PROBE_CLAMP_CLAMPED_VIEW.to_bits(),
        PROBE_CLAMP_CLIPPED_VIEW.to_bits(),
        PROBE_CLAMP_BUFFER.to_bits(),
        PROBE_CLAMP_SHADER_MODULE.to_bits(),
        PROBE_CLAMP_PIPELINE_LAYOUT.to_bits(),
        PROBE_CLAMP_CLAMPED_PIPELINE.to_bits(),
        PROBE_CLAMP_CLIPPED_PIPELINE.to_bits(),
        PROBE_CLAMP_COMMAND_BUFFER.to_bits(),
        PROBE_CLAMP_QUEUE.to_bits(),
        PROBE_CLAMP_READBACK.to_bits(),
    ] {
        assert_eq!(
            bits >> 32,
            14,
            "every depth-clamp handle is generation fourteen"
        );
    }
    // The pairs that share a generation are kept apart by their indices.
    assert_ne!(
        PROBE_CLAMP_CLAMPED_IMAGE.to_bits(),
        PROBE_CLAMP_CLIPPED_IMAGE.to_bits()
    );
    assert_ne!(
        PROBE_CLAMP_CLAMPED_VIEW.to_bits(),
        PROBE_CLAMP_CLIPPED_VIEW.to_bits()
    );
    assert_ne!(
        PROBE_CLAMP_CLAMPED_PIPELINE.to_bits(),
        PROBE_CLAMP_CLIPPED_PIPELINE.to_bits()
    );
    // A generation clear of the indirect-dispatch probe (`13 << 32`), the
    // nearest neighbour.
    assert_ne!(
        PROBE_CLAMP_BUFFER.to_bits(),
        PROBE_DISPATCH_INDIRECT_HOST_BUFFER.to_bits()
    );
}

/// **The two copies land in two blocks of one buffer, in the order the gate
/// reads them**, and the second block's offset is 256-aligned — which
/// `copyTextureToBuffer` requires and a size that was not a whole number of
/// rows would break.
#[test]
fn the_clamp_copies_fill_two_blocks_of_one_buffer() {
    let clamped = probe_clamp_copy(PROBE_CLAMP_CLAMPED_IMAGE, 0);
    let clipped = probe_clamp_copy(PROBE_CLAMP_CLIPPED_IMAGE, PROBE_CLAMP_BLOCK_BYTES);
    assert_eq!(clamped.buffer, clipped.buffer);
    assert_eq!(clamped.buffer_offset, 0);
    assert_eq!(clipped.buffer_offset, PROBE_CLAMP_BLOCK_BYTES);
    assert_eq!(PROBE_CLAMP_BLOCK_BYTES % 256, 0);
    assert_eq!(
        probe_clamp_buffer_desc().size,
        PROBE_CLAMP_BLOCK_BYTES * 2,
        "the buffer holds both blocks and nothing more"
    );
    assert_eq!(
        (PROBE_CLAMP_SIZE as u64) * 4 % 256,
        0,
        "the rows are aligned"
    );
    assert_ne!(clamped.image, clipped.image);
}

/// **A device without `depth-clip-control` gets no frame at all**, and says
/// so by name.
///
/// The alternative is the failure this repository names outright: a probe
/// that quietly built both pipelines unclamped would read back two identical
/// blocks, and "not supported here" would arrive as "passed".
#[test]
fn the_clamp_export_is_refused_on_a_device_without_the_feature() {
    open_device();
    assert_eq!(__crcbl_web_gpu_probe_clamp_supported(), 0);
    assert_eq!(__crcbl_web_gpu_probe_clamp(), 0);
    assert!(take_frame().is_empty(), "a refused request encodes nothing");
    assert_eq!(__crcbl_web_gpu_probe_clamp_state(), CLAMP_UNSUPPORTED);
    assert_eq!(__crcbl_web_gpu_probe_clamp_bytes_len(), 0);
}

/// **One export, a whole frame**: two targets, two pipelines that differ only
/// in the flag, a pass into each, two copies into one buffer, and the
/// readback — then the answer reaching the bytes exports.
///
/// The two `CreateGraphicsPipeline` commands are read out of the frame and
/// their flags asserted, rather than only their names: a frame that built two
/// unclamped pipelines has the same command names and replays to two
/// identical blocks, which is precisely the reading this probe must not be
/// able to produce by accident. A `cargo test` has no `navigator.gpu`, so the
/// replayer is stood in for by a `ReplyWriter` — which is why this proves the
/// state machine and the browser gate proves the pixels.
#[test]
fn the_clamp_export_encodes_two_passes_that_differ_only_in_the_flag() {
    grant(&granted("has depth clip control"));
    assert_eq!(__crcbl_web_gpu_probe_device(), 1);
    assert_eq!(take_frame().len(), 1);
    let mut replies = ReplyWriter::new();
    replies.device(
        1,
        &DeviceCaps {
            features: Features::COMPUTE | Features::DEPTH_CLAMP,
            ..device_caps()
        },
    );
    deliver(replies.bytes());
    assert_eq!(__crcbl_web_gpu_probe_device_state(), DEVICE_OPENED);

    assert_eq!(__crcbl_web_gpu_probe_clamp_supported(), 1);
    assert_eq!(__crcbl_web_gpu_probe_clamp(), 1);
    let frame = take_frame();
    let names: Vec<&str> = frame.iter().map(Command::name).collect();
    assert_eq!(
        names,
        vec![
            "CreateImage",
            "CreateImageView",
            "CreateImage",
            "CreateImageView",
            "CreateBuffer",
            "CreateShaderModule",
            "CreatePipelineLayout",
            "CreateGraphicsPipeline",
            "CreateGraphicsPipeline",
            "CreateCommandEncoder",
            "BeginRenderPass",
            "BindGraphicsPipeline",
            "Draw",
            "EndRenderPass",
            "BeginRenderPass",
            "BindGraphicsPipeline",
            "Draw",
            "EndRenderPass",
            "CopyImageToBuffer",
            "CopyImageToBuffer",
            "Finish",
            "Submit",
            "RequestReadback",
        ],
        "each pipeline draws into a target of its own, and both are copied out"
    );
    let flags: Vec<(GraphicsPipelineHandle, bool)> = frame
        .iter()
        .filter_map(|command| match command {
            Command::CreateGraphicsPipeline {
                pipeline,
                primitive,
                ..
            } => Some((*pipeline, primitive.depth_clamp)),
            _ => None,
        })
        .collect();
    assert_eq!(
        flags,
        vec![
            (PROBE_CLAMP_CLAMPED_PIPELINE, true),
            (PROBE_CLAMP_CLIPPED_PIPELINE, false),
        ],
        "exactly one of the two pipelines carries depth_clamp"
    );
    // The clamped target is copied to offset zero, so the first block the
    // gate reads is the one the flag was set for.
    let offsets: Vec<(ImageHandle, u64)> = frame
        .iter()
        .filter_map(|command| match command {
            Command::CopyImageToBuffer {
                image,
                buffer_offset,
                ..
            } => Some((*image, *buffer_offset)),
            _ => None,
        })
        .collect();
    assert_eq!(
        offsets,
        vec![
            (PROBE_CLAMP_CLAMPED_IMAGE, 0),
            (PROBE_CLAMP_CLIPPED_IMAGE, PROBE_CLAMP_BLOCK_BYTES),
        ]
    );
    assert_eq!(__crcbl_web_gpu_probe_clamp_state(), CLAMP_REQUESTED);

    // The poll, and the answer that resolves it.
    assert_eq!(__crcbl_web_gpu_probe_clamp_poll(), 1);
    assert_eq!(__crcbl_web_gpu_probe_clamp_state(), CLAMP_WAITING);
    // The enumeration spent sequence 0 and the device request 1, so the
    // frame above occupies the next `frame.len()` and the poll follows it.
    let poll_sequence = 2 + frame.len() as u64;
    assert_eq!(
        take_frame(),
        vec![Command::PollReadback {
            readback: PROBE_CLAMP_READBACK,
        }]
    );
    let block = PROBE_CLAMP_BLOCK_BYTES as usize;
    let repeated = |colour: [u8; 4]| colour.into_iter().cycle().take(block);
    let bytes: Vec<u8> = repeated(PROBE_CLAMP_DRAW_BYTES)
        .chain(repeated(PROBE_CLAMP_CLEAR_BYTES))
        .collect();
    let mut replies = ReplyWriter::new();
    replies.readback_ready(poll_sequence, PROBE_CLAMP_READBACK, &bytes);
    deliver(replies.bytes());
    assert_eq!(__crcbl_web_gpu_probe_clamp_state(), CLAMP_READY);
    assert_eq!(
        u64::from(__crcbl_web_gpu_probe_clamp_bytes_len()),
        PROBE_CLAMP_BLOCK_BYTES * 2
    );
    let ptr = __crcbl_web_gpu_probe_clamp_bytes_ptr();
    assert!(!ptr.is_null());
    // SAFETY: the length above is the probe's own, and nothing has called
    // back into wasm since it was read.
    let read = unsafe { core::slice::from_raw_parts(ptr, block * 2) };
    assert_eq!(&read[..4], &PROBE_CLAMP_DRAW_BYTES);
    assert_eq!(&read[block..block + 4], &PROBE_CLAMP_CLEAR_BYTES);
}

/// The depth-clamp probe's `Failed` reaches the ABI: the state export answers
/// [`CLAMP_FAILED`] and the reason exports carry the browser's own words.
#[test]
fn the_clamp_failure_reaches_the_state_and_reason_exports() {
    PROBE.with(|probe| {
        probe.borrow_mut().clamp = GatedReadbackState::Active(ReadbackState::Failed {
            reason: "AbortError: Failed to execute 'mapAsync': the buffer was destroyed".to_owned(),
        });
    });
    assert_eq!(__crcbl_web_gpu_probe_clamp_state(), CLAMP_FAILED);
    assert_eq!(
        export_reason(
            __crcbl_web_gpu_probe_clamp_reason_ptr,
            __crcbl_web_gpu_probe_clamp_reason_len,
        ),
        "AbortError: Failed to execute 'mapAsync': the buffer was destroyed"
    );
}

/// **The shader paints the colour the gate calls "the quad landed here".**
#[test]
fn the_first_instance_wgsl_paints_the_colour_the_gate_asserts() {
    let colour = wgsl_colour(PROBE_FIRST_INSTANCE_DRAW_BYTES);
    assert!(
        PROBE_FIRST_INSTANCE_WGSL.contains(&colour),
        "the WGSL's fragment colour is the byte the readback is compared against: \
         {PROBE_FIRST_INSTANCE_WGSL}"
    );
}

/// **The quad the shader emits moves with the instance index, by a whole
/// half-target.**
///
/// The whole probe rests on this: a vertex shader that never read
/// `@builtin(instance_index)` would paint the same half in both targets
/// whatever `firstInstance` carried, and a gate reading one target alone
/// would call that a pass. The shift is one full unit of clip space, which is
/// the quad's own width, so the two instances tile the target rather than
/// overlapping by a texel — a near-miss the tally could not name.
#[test]
fn the_first_instance_wgsl_shifts_the_quad_by_the_instance_index() {
    assert!(
        PROBE_FIRST_INSTANCE_WGSL.contains("@builtin(instance_index) instance: u32"),
        "the vertex shader takes the instance index: {PROBE_FIRST_INSTANCE_WGSL}"
    );
    assert!(
        PROBE_FIRST_INSTANCE_WGSL.contains("corner.x + f32(instance)"),
        "the quad's x moves with it: {PROBE_FIRST_INSTANCE_WGSL}"
    );
    // The corner array spans exactly the left half, so `+ 1.0` lands the next
    // instance on exactly the right half and nowhere else.
    for corner in ["vec2<f32>(-1.0, -1.0)", "vec2<f32>(0.0, 1.0)"] {
        assert!(
            PROBE_FIRST_INSTANCE_WGSL.contains(corner),
            "the quad spans -1..0 in x: {PROBE_FIRST_INSTANCE_WGSL}"
        );
    }
}

/// **The two colours are not a channel permutation of each other and their
/// alphas differ**, so a path that swapped `r` and `b` on the way out cannot
/// turn "cleared" into "painted". Each colour channel is a mid-tone, away
/// from the `0` and `255` an untouched or saturated one reads as.
#[test]
fn the_two_first_instance_colours_survive_a_channel_swap() {
    let sorted = |bytes: [u8; 4]| {
        let mut rgb = [bytes[0], bytes[1], bytes[2]];
        rgb.sort_unstable();
        rgb
    };
    assert_ne!(
        sorted(PROBE_FIRST_INSTANCE_CLEAR_BYTES),
        sorted(PROBE_FIRST_INSTANCE_DRAW_BYTES)
    );
    assert_ne!(
        PROBE_FIRST_INSTANCE_CLEAR_BYTES[3],
        PROBE_FIRST_INSTANCE_DRAW_BYTES[3]
    );
    for bytes in [
        PROBE_FIRST_INSTANCE_CLEAR_BYTES,
        PROBE_FIRST_INSTANCE_DRAW_BYTES,
    ] {
        for channel in &bytes[..3] {
            assert!(
                *channel > 0 && *channel < 255,
                "every colour channel is a mid-tone: {bytes:?}"
            );
        }
    }
}

/// **The clear the passes load with is the untouched reading byte for
/// byte**, so a texel neither draw reached reads back as the value the gate
/// calls "cleared" rather than as something near it.
#[test]
fn the_first_instance_clear_is_the_colour_the_gate_asserts() {
    let clear = probe_first_instance_clear_value();
    for (channel, byte) in clear.color.iter().zip(PROBE_FIRST_INSTANCE_CLEAR_BYTES) {
        let encoded = (channel * 255.0).round() as u8;
        assert_eq!(encoded, byte, "the clear encodes to the untouched bytes");
    }
}

/// **The two argument structures differ in `firstInstance` and in nothing
/// else**, which is what makes the pair of readings a comparison rather than
/// two unrelated draws — and the decoy between them draws nothing, so a walk
/// that stepped by the packed size leaves the clear.
#[test]
fn the_first_instance_args_differ_in_first_instance_and_nothing_else() {
    let field = |structure: u64, index: usize| {
        let at = structure as usize + index * 4;
        u32::from_le_bytes(
            PROBE_FIRST_INSTANCE_ARGS_BYTES[at..at + 4]
                .try_into()
                .expect("four bytes"),
        )
    };
    let zero = PROBE_FIRST_INSTANCE_ZERO_OFFSET;
    let one = PROBE_FIRST_INSTANCE_ONE_OFFSET;
    // indexCount, instanceCount, firstIndex and baseVertex, which the two
    // structures share.
    for index in 0..4 {
        assert_eq!(
            field(zero, index),
            field(one, index),
            "the two structures agree on field {index}"
        );
    }
    assert_eq!(
        field(zero, 0),
        PROBE_FIRST_INSTANCE_INDEX_BYTES.len() as u32 / 2
    );
    assert_eq!(
        field(zero, 1),
        1,
        "one instance each, so instance_index is firstInstance"
    );
    assert_eq!(field(zero, 4), 0, "the control draws instance zero");
    assert_eq!(field(one, 4), 1, "the other draws instance one");
    // The decoy, one tight stride in, draws nothing.
    let decoy = u64::from(PROBE_INDIRECT_TIGHT_STRIDE);
    assert_eq!(field(decoy, 0), 0, "the decoy's indexCount draws nothing");
    // And the structure the second draw reads is wholly inside the buffer.
    assert!(
        one + u64::from(PROBE_INDIRECT_TIGHT_STRIDE)
            <= probe_first_instance_args_buffer_desc().size
    );
}

/// **Every first-instance handle is generation fifteen**, a generation past
/// the depth-clamp probe's `14 << 32` and every probe before it: the two
/// images, their two views, the three buffers, the module, the layout, the
/// pipeline, the command buffer, the queue and the readback are all live at
/// once and none may land in another probe's slot in the shared page.
#[test]
fn the_first_instance_handles_are_a_generation_past_every_other_probe() {
    for bits in [
        PROBE_FIRST_INSTANCE_ZERO_IMAGE.to_bits(),
        PROBE_FIRST_INSTANCE_ONE_IMAGE.to_bits(),
        PROBE_FIRST_INSTANCE_ZERO_VIEW.to_bits(),
        PROBE_FIRST_INSTANCE_ONE_VIEW.to_bits(),
        PROBE_FIRST_INSTANCE_BUFFER.to_bits(),
        PROBE_FIRST_INSTANCE_ARGS_BUFFER.to_bits(),
        PROBE_FIRST_INSTANCE_INDEX_BUFFER.to_bits(),
        PROBE_FIRST_INSTANCE_SHADER_MODULE.to_bits(),
        PROBE_FIRST_INSTANCE_PIPELINE_LAYOUT.to_bits(),
        PROBE_FIRST_INSTANCE_PIPELINE.to_bits(),
        PROBE_FIRST_INSTANCE_COMMAND_BUFFER.to_bits(),
        PROBE_FIRST_INSTANCE_QUEUE.to_bits(),
        PROBE_FIRST_INSTANCE_READBACK.to_bits(),
    ] {
        assert_eq!(
            bits >> 32,
            15,
            "every first-instance handle is generation fifteen"
        );
    }
    // The sets that share a generation are kept apart by their indices.
    assert_ne!(
        PROBE_FIRST_INSTANCE_ZERO_IMAGE.to_bits(),
        PROBE_FIRST_INSTANCE_ONE_IMAGE.to_bits()
    );
    assert_ne!(
        PROBE_FIRST_INSTANCE_ZERO_VIEW.to_bits(),
        PROBE_FIRST_INSTANCE_ONE_VIEW.to_bits()
    );
    for other in [
        PROBE_FIRST_INSTANCE_ARGS_BUFFER.to_bits(),
        PROBE_FIRST_INSTANCE_INDEX_BUFFER.to_bits(),
    ] {
        assert_ne!(PROBE_FIRST_INSTANCE_BUFFER.to_bits(), other);
    }
    assert_ne!(
        PROBE_FIRST_INSTANCE_ARGS_BUFFER.to_bits(),
        PROBE_FIRST_INSTANCE_INDEX_BUFFER.to_bits()
    );
    // A generation clear of the depth-clamp probe (`14 << 32`), the nearest
    // neighbour.
    assert_ne!(
        PROBE_FIRST_INSTANCE_BUFFER.to_bits(),
        PROBE_CLAMP_BUFFER.to_bits()
    );
}

/// **The two copies land in two blocks of one buffer, in the order the gate
/// reads them**, and the second block's offset is 256-aligned — which
/// `copyTextureToBuffer` requires and a size that was not a whole number of
/// rows would break.
#[test]
fn the_first_instance_copies_fill_two_blocks_of_one_buffer() {
    let zero = probe_first_instance_copy(PROBE_FIRST_INSTANCE_ZERO_IMAGE, 0);
    let one = probe_first_instance_copy(
        PROBE_FIRST_INSTANCE_ONE_IMAGE,
        PROBE_FIRST_INSTANCE_BLOCK_BYTES,
    );
    assert_eq!(zero.buffer, one.buffer);
    assert_eq!(zero.buffer_offset, 0);
    assert_eq!(one.buffer_offset, PROBE_FIRST_INSTANCE_BLOCK_BYTES);
    assert_eq!(PROBE_FIRST_INSTANCE_BLOCK_BYTES % 256, 0);
    assert_eq!(
        probe_first_instance_buffer_desc().size,
        PROBE_FIRST_INSTANCE_BLOCK_BYTES * 2,
        "the buffer holds both blocks and nothing more"
    );
    assert_eq!(
        (PROBE_FIRST_INSTANCE_SIZE as u64) * 4 % 256,
        0,
        "the rows are aligned"
    );
    assert_ne!(zero.image, one.image);
}

/// **A device without `indirect-first-instance` gets no frame at all**, and
/// says so by name.
///
/// The alternative is the failure this repository names outright: a probe
/// that quietly zeroed both structures would read back two identical blocks,
/// and "not supported here" would arrive as "passed".
#[test]
fn the_first_instance_export_is_refused_on_a_device_without_the_feature() {
    open_device();
    assert_eq!(__crcbl_web_gpu_probe_first_instance_supported(), 0);
    assert_eq!(__crcbl_web_gpu_probe_first_instance(), 0);
    assert!(take_frame().is_empty(), "a refused request encodes nothing");
    assert_eq!(
        __crcbl_web_gpu_probe_first_instance_state(),
        FIRST_INSTANCE_UNSUPPORTED
    );
    assert_eq!(__crcbl_web_gpu_probe_first_instance_bytes_len(), 0);
}

/// **One export, a whole frame**: two targets, one pipeline, the two buffer
/// writes, a pass into each target with a draw of its own, two copies into
/// one buffer, and the readback — then the answer reaching the bytes exports.
///
/// The two `DrawIndexedIndirect` commands are read out of the frame and their
/// offsets asserted, rather than only their names: a frame whose two draws
/// read the same structure has the same command names and replays to two
/// identical blocks, which is precisely the reading this probe must not be
/// able to produce by accident. A `cargo test` has no `navigator.gpu`, so the
/// replayer is stood in for by a `ReplyWriter` — which is why this proves the
/// state machine and the browser gate proves the pixels.
#[test]
fn the_first_instance_export_encodes_two_draws_that_differ_only_in_the_offset() {
    grant(&granted("has indirect first instance"));
    assert_eq!(__crcbl_web_gpu_probe_device(), 1);
    assert_eq!(take_frame().len(), 1);
    let mut replies = ReplyWriter::new();
    replies.device(
        1,
        &DeviceCaps {
            features: Features::COMPUTE | Features::INDIRECT_FIRST_INSTANCE,
            ..device_caps()
        },
    );
    deliver(replies.bytes());
    assert_eq!(__crcbl_web_gpu_probe_device_state(), DEVICE_OPENED);

    assert_eq!(__crcbl_web_gpu_probe_first_instance_supported(), 1);
    assert_eq!(__crcbl_web_gpu_probe_first_instance(), 1);
    let frame = take_frame();
    let names: Vec<&str> = frame.iter().map(Command::name).collect();
    assert_eq!(
        names,
        vec![
            "CreateImage",
            "CreateImageView",
            "CreateImage",
            "CreateImageView",
            "CreateBuffer",
            "CreateBuffer",
            "CreateBuffer",
            "CreateShaderModule",
            "CreatePipelineLayout",
            "CreateGraphicsPipeline",
            "WriteBuffer",
            "WriteBuffer",
            "CreateCommandEncoder",
            "BeginRenderPass",
            "BindGraphicsPipeline",
            "BindIndexBuffer",
            "DrawIndexedIndirect",
            "EndRenderPass",
            "BeginRenderPass",
            "BindGraphicsPipeline",
            "BindIndexBuffer",
            "DrawIndexedIndirect",
            "EndRenderPass",
            "CopyImageToBuffer",
            "CopyImageToBuffer",
            "Finish",
            "Submit",
            "RequestReadback",
        ],
        "each draw is in a pass of its own, into a target of its own, and both are copied out"
    );
    let draws: Vec<(BufferHandle, u64, u32)> = frame
        .iter()
        .filter_map(|command| match command {
            Command::DrawIndexedIndirect {
                buffer,
                offset,
                draw_count,
                ..
            } => Some((*buffer, *offset, *draw_count)),
            _ => None,
        })
        .collect();
    assert_eq!(
        draws,
        vec![
            (
                PROBE_FIRST_INSTANCE_ARGS_BUFFER,
                PROBE_FIRST_INSTANCE_ZERO_OFFSET,
                PROBE_FIRST_INSTANCE_DRAWS,
            ),
            (
                PROBE_FIRST_INSTANCE_ARGS_BUFFER,
                PROBE_FIRST_INSTANCE_ONE_OFFSET,
                PROBE_FIRST_INSTANCE_DRAWS,
            ),
        ],
        "one args buffer, two offsets, and the offsets are the two structures'"
    );
    // The zero draw's target is copied to offset zero, so the first block the
    // gate reads is the one whose `firstInstance` was zero.
    let offsets: Vec<(ImageHandle, u64)> = frame
        .iter()
        .filter_map(|command| match command {
            Command::CopyImageToBuffer {
                image,
                buffer_offset,
                ..
            } => Some((*image, *buffer_offset)),
            _ => None,
        })
        .collect();
    assert_eq!(
        offsets,
        vec![
            (PROBE_FIRST_INSTANCE_ZERO_IMAGE, 0),
            (
                PROBE_FIRST_INSTANCE_ONE_IMAGE,
                PROBE_FIRST_INSTANCE_BLOCK_BYTES
            ),
        ]
    );
    assert_eq!(
        __crcbl_web_gpu_probe_first_instance_state(),
        FIRST_INSTANCE_REQUESTED
    );

    // The poll, and the answer that resolves it.
    assert_eq!(__crcbl_web_gpu_probe_first_instance_poll(), 1);
    assert_eq!(
        __crcbl_web_gpu_probe_first_instance_state(),
        FIRST_INSTANCE_WAITING
    );
    // The enumeration spent sequence 0 and the device request 1, so the
    // frame above occupies the next `frame.len()` and the poll follows it.
    let poll_sequence = 2 + frame.len() as u64;
    assert_eq!(
        take_frame(),
        vec![Command::PollReadback {
            readback: PROBE_FIRST_INSTANCE_READBACK,
        }]
    );
    let block = PROBE_FIRST_INSTANCE_BLOCK_BYTES as usize;
    let half = |left: [u8; 4], right: [u8; 4]| {
        let mut rows: Vec<u8> = Vec::with_capacity(block);
        for _ in 0..PROBE_FIRST_INSTANCE_SIZE {
            for column in 0..PROBE_FIRST_INSTANCE_SIZE {
                rows.extend_from_slice(if column < PROBE_FIRST_INSTANCE_SIZE / 2 {
                    &left
                } else {
                    &right
                });
            }
        }
        rows
    };
    let mut bytes = half(
        PROBE_FIRST_INSTANCE_DRAW_BYTES,
        PROBE_FIRST_INSTANCE_CLEAR_BYTES,
    );
    bytes.extend(half(
        PROBE_FIRST_INSTANCE_CLEAR_BYTES,
        PROBE_FIRST_INSTANCE_DRAW_BYTES,
    ));
    let mut replies = ReplyWriter::new();
    replies.readback_ready(poll_sequence, PROBE_FIRST_INSTANCE_READBACK, &bytes);
    deliver(replies.bytes());
    assert_eq!(
        __crcbl_web_gpu_probe_first_instance_state(),
        FIRST_INSTANCE_READY
    );
    assert_eq!(
        u64::from(__crcbl_web_gpu_probe_first_instance_bytes_len()),
        PROBE_FIRST_INSTANCE_BLOCK_BYTES * 2
    );
    let ptr = __crcbl_web_gpu_probe_first_instance_bytes_ptr();
    assert!(!ptr.is_null());
    // SAFETY: the length above is the probe's own, and nothing has called
    // back into wasm since it was read.
    let read = unsafe { core::slice::from_raw_parts(ptr, block * 2) };
    // The first texel of each block, and the first texel past each block's
    // half — which is where the two draws disagree.
    let midpoint = (PROBE_FIRST_INSTANCE_SIZE / 2) as usize * 4;
    assert_eq!(&read[..4], &PROBE_FIRST_INSTANCE_DRAW_BYTES);
    assert_eq!(
        &read[midpoint..midpoint + 4],
        &PROBE_FIRST_INSTANCE_CLEAR_BYTES
    );
    assert_eq!(&read[block..block + 4], &PROBE_FIRST_INSTANCE_CLEAR_BYTES);
    assert_eq!(
        &read[block + midpoint..block + midpoint + 4],
        &PROBE_FIRST_INSTANCE_DRAW_BYTES
    );
}

/// The first-instance probe's `Failed` reaches the ABI: the state export
/// answers [`FIRST_INSTANCE_FAILED`] and the reason exports carry the
/// browser's own words.
#[test]
fn the_first_instance_failure_reaches_the_state_and_reason_exports() {
    PROBE.with(|probe| {
        probe.borrow_mut().first_instance = GatedReadbackState::Active(ReadbackState::Failed {
            reason: "AbortError: Failed to execute 'mapAsync': the buffer was destroyed".to_owned(),
        });
    });
    assert_eq!(
        __crcbl_web_gpu_probe_first_instance_state(),
        FIRST_INSTANCE_FAILED
    );
    assert_eq!(
        export_reason(
            __crcbl_web_gpu_probe_first_instance_reason_ptr,
            __crcbl_web_gpu_probe_first_instance_reason_len,
        ),
        "AbortError: Failed to execute 'mapAsync': the buffer was destroyed"
    );
}

/// **The shader really samples the texture the bind group holds.**
///
/// The whole of the fixture: a fragment shader returning a literal would
/// compile, run, paint one flat colour and read back as a browser that
/// sampled nothing. The call is matched with both of its bound operands
/// rather than by the name `textureSample` alone, so a shader that sampled
/// *something else* — a second texture, a different sampler — would not
/// satisfy it either.
#[test]
fn the_texture_sample_wgsl_samples_the_bound_texture() {
    for fragment in [
        "@group(0) @binding(0) var source: texture_2d<f32>;",
        "@group(0) @binding(1) var source_sampler: sampler;",
        "textureSample(source, source_sampler, varyings.uv)",
    ] {
        assert!(
            PROBE_TEXTURE_SAMPLE_WGSL.contains(fragment),
            "the shader binds a texture and a sampler and samples through \
             them: {PROBE_TEXTURE_SAMPLE_WGSL}"
        );
    }
}

/// **`v` is flipped against clip space and `u` is not.**
///
/// Clip space runs `y` up and texture space runs `v` down, so the row the
/// readback hands back first is `y = +1` and must be `v = 0`. Both halves are
/// asserted because both are wrong in a way that still renders: flip `u` as
/// well and the picture is rotated rather than mirrored, and a gate that only
/// knew one axis would name the other one's failure.
#[test]
fn the_texture_sample_wgsl_flips_v_and_not_u() {
    assert!(
        PROBE_TEXTURE_SAMPLE_WGSL.contains("vec2<f32>(0.5 + corner.x * 0.5, 0.5 - corner.y * 0.5)"),
        "u follows clip x and v is flipped against clip y: {PROBE_TEXTURE_SAMPLE_WGSL}"
    );
    // The corner array spans all of clip space, so the quad covers the whole
    // target and every one of its texels is a sample rather than a clear.
    for corner in ["vec2<f32>(-1.0, -1.0)", "vec2<f32>(1.0, 1.0)"] {
        assert!(
            PROBE_TEXTURE_SAMPLE_WGSL.contains(corner),
            "the quad spans -1..1 on both axes: {PROBE_TEXTURE_SAMPLE_WGSL}"
        );
    }
}

/// **No two of the five colours are a channel permutation of each other, no
/// colour is a permutation of itself, and no two share an alpha.**
///
/// Three separate claims, and each rules out a different silent failure. The
/// multiset rule is what makes a channel swap on the way out visible: with it
/// no permutation of any colour is any colour, so a swapped path cannot land
/// on a value the gate accepts. The alphas being pairwise distinct — and none
/// of them `255` — is what makes a dropped alpha visible, since a dropped one
/// reads back opaque. The clear is held to the same rules as the four, so
/// "nothing was drawn" cannot be mistaken for "the wrong texel".
#[test]
fn the_four_texture_sample_colours_survive_a_channel_swap() {
    let sorted = |bytes: [u8; 4]| {
        let mut rgb = [bytes[0], bytes[1], bytes[2]];
        rgb.sort_unstable();
        rgb
    };
    let colours = [
        ("top left", PROBE_TEXTURE_SAMPLE_TOP_LEFT_BYTES),
        ("top right", PROBE_TEXTURE_SAMPLE_TOP_RIGHT_BYTES),
        ("bottom left", PROBE_TEXTURE_SAMPLE_BOTTOM_LEFT_BYTES),
        ("bottom right", PROBE_TEXTURE_SAMPLE_BOTTOM_RIGHT_BYTES),
        ("the clear", PROBE_TEXTURE_SAMPLE_CLEAR_BYTES),
    ];
    for (name, colour) in colours {
        let rgb = sorted(colour);
        assert!(
            rgb[0] != rgb[1] && rgb[1] != rgb[2],
            "{name} has two channels alike, so swapping them leaves it unchanged: {colour:?}"
        );
        assert_ne!(
            colour[3], 255,
            "{name}'s alpha is opaque, which is what a dropped alpha channel reads back as"
        );
        assert_ne!(
            colour[3], 0,
            "{name}'s alpha is what an untouched one reads as"
        );
    }
    for (at, (name, colour)) in colours.iter().enumerate() {
        for (other_name, other) in &colours[at + 1..] {
            assert_ne!(
                sorted(*colour),
                sorted(*other),
                "{name} and {other_name} are channel permutations of each other, so a swap on \
                 the way out turns one into the other"
            );
            assert_ne!(
                colour[3], other[3],
                "{name} and {other_name} share an alpha"
            );
        }
    }
}

/// **The upload puts each colour in the texel whose quadrant the gate reads
/// it back from**, and puts the two rows a padded row apart.
///
/// The bytes are built rather than written out, so this is what says the
/// build is right: a loop that wrote the bottom row at the wrong offset would
/// upload two texels of black and the browser gate would report the failure
/// as "the wrong colour" with no hint of where it came from.
#[test]
fn the_texture_sample_upload_places_each_colour_in_its_own_texel() {
    let row = PROBE_TEXTURE_SAMPLE_UPLOAD_ROW_TEXELS as usize * 4;
    let bytes = &PROBE_TEXTURE_SAMPLE_UPLOAD_BYTES;
    assert_eq!(&bytes[..4], &PROBE_TEXTURE_SAMPLE_TOP_LEFT_BYTES);
    assert_eq!(&bytes[4..8], &PROBE_TEXTURE_SAMPLE_TOP_RIGHT_BYTES);
    assert_eq!(
        &bytes[row..row + 4],
        &PROBE_TEXTURE_SAMPLE_BOTTOM_LEFT_BYTES
    );
    assert_eq!(
        &bytes[row + 4..row + 8],
        &PROBE_TEXTURE_SAMPLE_BOTTOM_RIGHT_BYTES
    );
    // The gap between the two rows is padding the copy skips, and it is only
    // padding while nothing is written into it.
    assert!(
        bytes[8..row].iter().all(|byte| *byte == 0),
        "the space between the two rows carries a colour, so the row pitch is not what it says"
    );
    assert_eq!(
        bytes.len() as u64,
        probe_texture_sample_upload_buffer_desc().size,
        "the buffer is sized from these bytes"
    );
    // The row pitch reaches WebGPU as a `bytesPerRow`, which a copy this deep
    // requires to be 256-aligned. The seam carries it in texels.
    assert_eq!(row % 256, 0, "the padded row is not a legal bytesPerRow");
    assert_eq!(
        probe_texture_sample_upload_copy().buffer_row_length,
        PROBE_TEXTURE_SAMPLE_UPLOAD_ROW_TEXELS,
        "the copy reads the rows at the pitch these bytes were laid out at"
    );
}

/// **One export, a whole frame**: the source and its view, the target and
/// its view, the two buffers, the sampler, the layout and the group built
/// against it, the module, the pipeline layout and the pipeline, the upload
/// write and copy, a pass that binds the group and draws, the copy out and
/// the readback — then the answer reaching the bytes exports.
///
/// The bind and the draw are read out of the frame and their operands
/// asserted rather than only their names: a pass that bound the group to a
/// slot the pipeline layout does not declare, or drew a vertex count that
/// covered half the target, has the same command names and replays to a
/// picture. A `cargo test` has no `navigator.gpu`, so the replayer is stood
/// in for by a `ReplyWriter` — which is why this proves the state machine and
/// the browser gate proves the pixels.
#[test]
fn the_texture_sample_export_encodes_the_upload_the_bind_group_and_the_sampling_pass() {
    open_device();
    assert_eq!(__crcbl_web_gpu_probe_texture_sample(), 1);
    let frame = take_frame();
    let names: Vec<&str> = frame.iter().map(Command::name).collect();
    assert_eq!(
        names,
        vec![
            "CreateImage",
            "CreateImageView",
            "CreateImage",
            "CreateImageView",
            "CreateBuffer",
            "CreateBuffer",
            "CreateSampler",
            "CreateBindGroupLayout",
            "CreateBindGroup",
            "CreateShaderModule",
            "CreatePipelineLayout",
            "CreateGraphicsPipeline",
            "WriteBuffer",
            "CreateCommandEncoder",
            "CopyBufferToImage",
            "BeginRenderPass",
            "BindGraphicsPipeline",
            "BindGroup",
            "Draw",
            "EndRenderPass",
            "CopyImageToBuffer",
            "Finish",
            "Submit",
            "RequestReadback",
        ],
        "the colours reach the source before the pass that samples it, and the target is \
         copied out after"
    );
    assert!(frame.contains(&Command::BindGroup {
        slot: 0,
        group: PROBE_TEXTURE_SAMPLE_BIND_GROUP,
        dynamic_offsets: Vec::new(),
        layout: PROBE_TEXTURE_SAMPLE_PIPELINE_LAYOUT,
    }));
    // The whole quad, one instance: a shorter range leaves part of the target
    // on the clear and the quadrant tallies would report it as a mixture.
    assert!(frame.contains(&Command::Draw {
        vertices: 0..PROBE_TEXTURE_SAMPLE_CORNERS,
        instances: 0..1,
    }));
    assert_eq!(
        __crcbl_web_gpu_probe_texture_sample_state(),
        TEXTURE_SAMPLE_REQUESTED
    );

    // The poll, and the answer that resolves it.
    assert_eq!(__crcbl_web_gpu_probe_texture_sample_poll(), 1);
    assert_eq!(
        __crcbl_web_gpu_probe_texture_sample_state(),
        TEXTURE_SAMPLE_WAITING
    );
    // `open_device` spent sequences 0 and 1, so the frame above occupies the
    // next `frame.len()` and the poll follows it.
    let poll_sequence = 2 + frame.len() as u64;
    assert_eq!(
        take_frame(),
        vec![Command::PollReadback {
            readback: PROBE_TEXTURE_SAMPLE_READBACK,
        }]
    );
    // A target whose four quadrants are the four source texels — what a
    // browser that sampled correctly hands back.
    let size = PROBE_TEXTURE_SAMPLE_SIZE as usize;
    let mut bytes: Vec<u8> = Vec::with_capacity(size * size * 4);
    for row in 0..size {
        for column in 0..size {
            bytes.extend_from_slice(match (row < size / 2, column < size / 2) {
                (true, true) => &PROBE_TEXTURE_SAMPLE_TOP_LEFT_BYTES,
                (true, false) => &PROBE_TEXTURE_SAMPLE_TOP_RIGHT_BYTES,
                (false, true) => &PROBE_TEXTURE_SAMPLE_BOTTOM_LEFT_BYTES,
                (false, false) => &PROBE_TEXTURE_SAMPLE_BOTTOM_RIGHT_BYTES,
            });
        }
    }
    let mut replies = ReplyWriter::new();
    replies.readback_ready(poll_sequence, PROBE_TEXTURE_SAMPLE_READBACK, &bytes);
    deliver(replies.bytes());
    assert_eq!(
        __crcbl_web_gpu_probe_texture_sample_state(),
        TEXTURE_SAMPLE_READY
    );
    assert_eq!(
        u64::from(__crcbl_web_gpu_probe_texture_sample_bytes_len()),
        PROBE_TEXTURE_SAMPLE_BLOCK_BYTES
    );
    let ptr = __crcbl_web_gpu_probe_texture_sample_bytes_ptr();
    assert!(!ptr.is_null());
    // SAFETY: the length above is the probe's own, and nothing has called
    // back into wasm since it was read.
    let read =
        unsafe { core::slice::from_raw_parts(ptr, PROBE_TEXTURE_SAMPLE_BLOCK_BYTES as usize) };
    // The first texel of each quadrant — the four corners the gate reads.
    let midpoint = size / 2 * 4;
    let half = size * size / 2 * 4;
    assert_eq!(&read[..4], &PROBE_TEXTURE_SAMPLE_TOP_LEFT_BYTES);
    assert_eq!(
        &read[midpoint..midpoint + 4],
        &PROBE_TEXTURE_SAMPLE_TOP_RIGHT_BYTES
    );
    assert_eq!(
        &read[half..half + 4],
        &PROBE_TEXTURE_SAMPLE_BOTTOM_LEFT_BYTES
    );
    assert_eq!(
        &read[half + midpoint..half + midpoint + 4],
        &PROBE_TEXTURE_SAMPLE_BOTTOM_RIGHT_BYTES
    );
}

/// **A device has to have opened first**, the readback probe's ordering
/// rule: every command the frame carries is a device method.
#[test]
fn a_texture_sample_request_before_a_device_opens_is_refused_and_encodes_nothing() {
    assert_eq!(__crcbl_web_gpu_probe_texture_sample(), 0);
    assert_eq!(__crcbl_web_gpu_stream_len(), 0);
    assert_eq!(
        __crcbl_web_gpu_probe_texture_sample_state(),
        TEXTURE_SAMPLE_UNASKED
    );
}

/// The texture-sampling probe's `Failed` reaches the ABI: the state export
/// answers [`TEXTURE_SAMPLE_FAILED`] and the reason exports carry the
/// browser's own words.
#[test]
fn the_texture_sample_failure_reaches_the_state_and_reason_exports() {
    PROBE.with(|probe| {
        probe.borrow_mut().texture_sample = ReadbackState::Failed {
            reason: "AbortError: Failed to execute 'mapAsync': the buffer was destroyed".to_owned(),
        };
    });
    assert_eq!(
        __crcbl_web_gpu_probe_texture_sample_state(),
        TEXTURE_SAMPLE_FAILED
    );
    assert_eq!(
        export_reason(
            __crcbl_web_gpu_probe_texture_sample_reason_ptr,
            __crcbl_web_gpu_probe_texture_sample_reason_len,
        ),
        "AbortError: Failed to execute 'mapAsync': the buffer was destroyed"
    );
}

/// Direct3D 11.3's `UNORMPromote` (functional specification §19.5.3),
/// transcribed — MSB extension, which is bit replication for these widths.
///
/// The specification's own listing spells the loop counter two ways
/// (`numBits` and `numbits`) and so does not terminate as written; what is
/// transcribed is the arithmetic it plainly describes, which for a 5-bit
/// input is `(v << 3) | (v >> 2)` and for a 6-bit one `(v << 2) | (v >> 4)`.
fn d3d_promote(value: u32, base_bits: u32) -> u8 {
    let mut remaining = 8 - base_bits;
    let mut input = value << remaining;
    let mut out = input;
    loop {
        input >>= base_bits;
        out |= input;
        if remaining <= base_bits {
            break;
        }
        remaining -= base_bits;
    }
    u8::try_from(out & 0xFF).expect("masked to a byte")
}

/// The Khronos Data Format Specification 1.3 §18.1 expansion — `value` over
/// its full scale, quantised to UNORM8 by round-to-nearest.
///
/// Integer arithmetic rather than floating point, so the rounding is the
/// one written here and not the one a platform's `libm` chose.
fn khronos_rational(value: u32, base_bits: u32) -> u8 {
    let full = (1 << base_bits) - 1;
    u8::try_from((value * 255 * 2 + full) / (2 * full)).expect("at most 255")
}

/// The four endpoints, each with the texel the gate expects from it.
fn bc_sample_colours() -> [(&'static str, u16, [u8; 4]); 4] {
    [
        (
            "top left",
            PROBE_BC_SAMPLE_TOP_LEFT_565,
            PROBE_BC_SAMPLE_TOP_LEFT_BYTES,
        ),
        (
            "top right",
            PROBE_BC_SAMPLE_TOP_RIGHT_565,
            PROBE_BC_SAMPLE_TOP_RIGHT_BYTES,
        ),
        (
            "bottom left",
            PROBE_BC_SAMPLE_BOTTOM_LEFT_565,
            PROBE_BC_SAMPLE_BOTTOM_LEFT_BYTES,
        ),
        (
            "bottom right",
            PROBE_BC_SAMPLE_BOTTOM_RIGHT_565,
            PROBE_BC_SAMPLE_BOTTOM_RIGHT_BYTES,
        ),
    ]
}

/// **Every one of the four decodes to the same bytes under both
/// specifications, and those bytes are the constants the gate asserts.**
///
/// This is what makes group AK's comparison exact rather than approximate,
/// and it is the reason the four are cube corners instead of the mid-tones
/// group AJ chose — see [`PROBE_BC_SAMPLE_TOP_LEFT_565`]. Both expansions
/// are written out here from their own specifications, so a constant that
/// drifted, an endpoint edited to something prettier, or a channel left off
/// a rail all fail by name.
///
/// **The vacuity guard is the last assertion, and it is the important one.**
/// "Both formulas agree" proves nothing if the two functions are the same
/// arithmetic twice, so the pair is first shown to *disagree* at a value the
/// fixture does not use. Without it this test would pass on two copies of
/// one mistake.
#[test]
fn the_four_bc_sample_colours_are_exact_on_every_decoder() {
    for (name, endpoint, expected) in bc_sample_colours() {
        let channels = [
            ("red", u32::from(endpoint >> 11), 5, expected[0]),
            ("green", u32::from((endpoint >> 5) & 0x3F), 6, expected[1]),
            ("blue", u32::from(endpoint & 0x1F), 5, expected[2]),
        ];
        for (channel, value, bits, want) in channels {
            let full = (1u32 << bits) - 1;
            assert!(
                value == 0 || value == full,
                "{name}'s {channel} is {value}, which is neither rail of a {bits}-bit \
                 endpoint — only 0.0 and 1.0 are exact under D3D 11.3 §19.5.2, and only \
                 there do the two expansions agree"
            );
            assert_eq!(
                d3d_promote(value, bits),
                want,
                "{name}'s {channel} is not what bit replication gives"
            );
            assert_eq!(
                khronos_rational(value, bits),
                want,
                "{name}'s {channel} is not what the Khronos rational gives"
            );
        }
        assert_eq!(
            expected[3], 255,
            "{name} is not opaque, and a four-colour BC1 block has no other alpha"
        );
    }
    // The two expansions really are different arithmetic: they part company
    // at 5-bit 3, 7, 24, 28 and 6-bit 11..=15, 48..=52, and this fixture
    // uses none of those precisely because they are ambiguous.
    assert_ne!(
        d3d_promote(15, 6),
        khronos_rational(15, 6),
        "the two expansions agree everywhere, so holding the endpoints to both proves nothing"
    );
    assert_ne!(d3d_promote(3, 5), khronos_rational(3, 5));
}

/// **The four are told apart by where they sit, which is what replaces group
/// AJ's multiset rule.**
///
/// A cube corner has two channels alike, so
/// [`PROBE_TEXTURE_SAMPLE_TOP_LEFT_BYTES`]'s rule cannot hold here and a
/// weaker, position-aware one does: no channel permutation carries this
/// *ordered* four onto itself, so a swap on the way out moves at least one
/// quadrant off the colour that quadrant expects. A channel stuck at either
/// rail is held the same way.
///
/// **What is deliberately absent is an alpha claim.** Every one of the four
/// is opaque because a four-colour BC1 block is, so a dropped alpha reads
/// back correct here; group AJ is where that is caught. The clear keeps an
/// alpha below `255` only so "nothing was drawn" stays its own reading.
#[test]
fn the_four_bc_sample_colours_are_told_apart_where_they_sit() {
    let colours: Vec<[u8; 4]> = bc_sample_colours()
        .iter()
        .map(|(_, _, bytes)| *bytes)
        .collect();
    for (at, colour) in colours.iter().enumerate() {
        for other in &colours[at + 1..] {
            assert_ne!(colour, other, "two quadrants expect the same colour");
        }
        assert_ne!(
            *colour, PROBE_TEXTURE_SAMPLE_CLEAR_BYTES,
            "a quadrant expects the clear, so 'nothing was drawn' cannot be told from a pass"
        );
    }
    assert_ne!(
        PROBE_TEXTURE_SAMPLE_CLEAR_BYTES[3], 255,
        "the clear is opaque like the four, so its alpha adds nothing to telling it apart"
    );
    // Every non-identity permutation of the three colour channels.
    for swap in [[0, 2, 1], [1, 0, 2], [1, 2, 0], [2, 0, 1], [2, 1, 0]] {
        assert!(
            colours
                .iter()
                .any(|c| [c[swap[0]], c[swap[1]], c[swap[2]]] != [c[0], c[1], c[2]]),
            "channel permutation {swap:?} carries all four colours onto themselves, so a \
             path that swapped those channels would read back as a pass"
        );
    }
    // A channel held at either rail has to move at least one quadrant.
    for channel in 0..3 {
        for rail in [0u8, 255] {
            assert!(
                colours.iter().any(|c| c[channel] != rail),
                "every quadrant already has channel {channel} at {rail}, so a channel stuck \
                 there would be invisible"
            );
        }
    }
}

/// **Every block is opaque four-colour mode and every index selects the
/// endpoint**, which is the whole reason the readback can be compared byte
/// for byte.
///
/// A block whose index bytes were not zero would select an interpolated
/// palette entry, and those are not exact under either specification — see
/// [`probe_bc_sample_block`].
#[test]
fn the_bc_sample_blocks_select_only_their_endpoint() {
    for (name, endpoint, _) in bc_sample_colours() {
        let block = probe_bc_sample_block(endpoint);
        assert_eq!(
            block.len(),
            PROBE_BC_SAMPLE_BLOCK_SIZE as usize,
            "{name}'s block is not the format's block size"
        );
        assert_eq!(
            u16::from_le_bytes([block[0], block[1]]),
            endpoint,
            "{name}'s color0 is not little-endian in bytes 0 and 1"
        );
        assert_eq!(
            u16::from_le_bytes([block[2], block[3]]),
            PROBE_BC_SAMPLE_COLOR1,
            "{name}'s color1 is not where the format puts it"
        );
        assert!(
            endpoint > PROBE_BC_SAMPLE_COLOR1,
            "{name} has color0 <= color1, which is the three-colour mode where index 3 is \
             transparent black rather than the opaque four-colour one"
        );
        assert!(
            block[4..].iter().all(|byte| *byte == 0),
            "{name} has a non-zero index, so some texel selects an interpolated entry no \
             specification pins: {block:?}"
        );
    }
}

/// **The upload puts each block in the quadrant the gate reads it back
/// from**, and puts the two block rows a padded row apart.
#[test]
fn the_bc_sample_upload_places_each_block_in_its_own_quadrant() {
    let row = BC_SAMPLE_UPLOAD_ROW_BYTES;
    let size = PROBE_BC_SAMPLE_BLOCK_SIZE as usize;
    let bytes = &PROBE_BC_SAMPLE_UPLOAD_BYTES;
    assert_eq!(
        &bytes[..size],
        &probe_bc_sample_block(PROBE_BC_SAMPLE_TOP_LEFT_565)
    );
    assert_eq!(
        &bytes[size..size * 2],
        &probe_bc_sample_block(PROBE_BC_SAMPLE_TOP_RIGHT_565)
    );
    assert_eq!(
        &bytes[row..row + size],
        &probe_bc_sample_block(PROBE_BC_SAMPLE_BOTTOM_LEFT_565)
    );
    assert_eq!(
        &bytes[row + size..row + size * 2],
        &probe_bc_sample_block(PROBE_BC_SAMPLE_BOTTOM_RIGHT_565)
    );
    // The gap between the two block rows is padding the copy skips, and it
    // is only padding while nothing is written into it.
    assert!(
        bytes[size * 2..row].iter().all(|byte| *byte == 0),
        "the space between the two block rows carries a block, so the row pitch is not what \
         it says"
    );
    assert_eq!(
        bytes.len() as u64,
        probe_bc_sample_upload_buffer_desc().size,
        "the buffer is sized from these bytes"
    );
}

/// **The padded pitch is a legal `bytesPerRow` and a tight one would not
/// be**, which is the only reason this copy names a pitch at all.
///
/// The second assertion is what keeps the first from being decoration: if a
/// tightly packed row were already aligned, the padding would buy nothing
/// and the constant should go.
#[test]
fn the_bc_sample_upload_row_is_a_legal_bytes_per_row() {
    let alignment = BYTES_PER_ROW_ALIGNMENT as usize;
    assert_eq!(
        BC_SAMPLE_UPLOAD_ROW_BYTES % alignment,
        0,
        "the padded row is not a legal bytesPerRow"
    );
    let blocks_across = (PROBE_BC_SAMPLE_SOURCE_SIZE / PROBE_BC_SAMPLE_BLOCK_TEXELS) as usize;
    let tight = blocks_across * PROBE_BC_SAMPLE_BLOCK_SIZE as usize;
    assert_ne!(
        tight % alignment,
        0,
        "a tightly packed block row is already aligned, so the padded pitch buys nothing"
    );
    const {
        assert!(
            PROBE_BC_SAMPLE_SOURCE_SIZE / PROBE_BC_SAMPLE_BLOCK_TEXELS > 1,
            "the copy is one block row deep, and the alignment rule only applies past that"
        );
    }
    let copy = probe_bc_sample_upload_copy();
    assert_eq!(
        copy.buffer_row_length, PROBE_BC_SAMPLE_UPLOAD_ROW_TEXELS,
        "the copy reads the rows at the pitch these bytes were laid out at"
    );
    assert_eq!(
        copy.buffer_image_height, 0,
        "the copy's height carries no alignment rule and should stay tightly packed"
    );
    // The extent takes no block conversion — dividing it as well would copy
    // a quarter of the image.
    assert_eq!(
        copy.image_extent,
        Extent3d::d2(PROBE_BC_SAMPLE_SOURCE_SIZE, PROBE_BC_SAMPLE_SOURCE_SIZE)
    );
}

/// The BC probe's handles are a generation past every other probe's, so no
/// object it creates can collide with one still live from another frame.
#[test]
fn the_bc_sample_handles_are_a_generation_past_every_other_probe() {
    for bits in [
        PROBE_BC_SAMPLE_SOURCE_IMAGE.to_bits(),
        PROBE_BC_SAMPLE_TARGET_IMAGE.to_bits(),
        PROBE_BC_SAMPLE_SOURCE_VIEW.to_bits(),
        PROBE_BC_SAMPLE_TARGET_VIEW.to_bits(),
        PROBE_BC_SAMPLE_UPLOAD_BUFFER.to_bits(),
        PROBE_BC_SAMPLE_BUFFER.to_bits(),
        PROBE_BC_SAMPLE_SAMPLER.to_bits(),
        PROBE_BC_SAMPLE_BIND_GROUP_LAYOUT.to_bits(),
        PROBE_BC_SAMPLE_BIND_GROUP.to_bits(),
        PROBE_BC_SAMPLE_SHADER_MODULE.to_bits(),
        PROBE_BC_SAMPLE_PIPELINE_LAYOUT.to_bits(),
        PROBE_BC_SAMPLE_PIPELINE.to_bits(),
        PROBE_BC_SAMPLE_COMMAND_BUFFER.to_bits(),
        PROBE_BC_SAMPLE_QUEUE.to_bits(),
        PROBE_BC_SAMPLE_READBACK.to_bits(),
    ] {
        assert_eq!(
            bits >> 32,
            17,
            "every bc-sample handle is generation seventeen"
        );
    }
    // The sets that share a generation are kept apart by their indices.
    assert_ne!(
        PROBE_BC_SAMPLE_SOURCE_IMAGE.to_bits(),
        PROBE_BC_SAMPLE_TARGET_IMAGE.to_bits()
    );
    assert_ne!(
        PROBE_BC_SAMPLE_SOURCE_VIEW.to_bits(),
        PROBE_BC_SAMPLE_TARGET_VIEW.to_bits()
    );
    assert_ne!(
        PROBE_BC_SAMPLE_UPLOAD_BUFFER.to_bits(),
        PROBE_BC_SAMPLE_BUFFER.to_bits()
    );
    // A generation clear of the texture-sampling probe, the nearest
    // neighbour — and the one whose objects are still live when this frame
    // is encoded.
    assert_ne!(
        PROBE_BC_SAMPLE_SOURCE_IMAGE.to_bits(),
        PROBE_TEXTURE_SAMPLE_SOURCE_IMAGE.to_bits()
    );
    assert_ne!(
        PROBE_BC_SAMPLE_SAMPLER.to_bits(),
        PROBE_TEXTURE_SAMPLE_SAMPLER.to_bits()
    );
}

/// **A device without `texture-compression-bc` gets no frame at all**, and
/// says so by name.
///
/// This is the arm CI's Linux runner takes, so it is the one that most needs
/// to not read as covered: the browser gate holds it to the browser's own
/// refusal of a `bc1-rgba-unorm` texture, and this holds wasm to encoding
/// nothing rather than encoding a frame every command of which would be
/// refused.
#[test]
fn the_bc_sample_export_is_refused_on_a_device_without_the_feature() {
    open_device();
    assert_eq!(__crcbl_web_gpu_probe_bc_sample_supported(), 0);
    assert_eq!(__crcbl_web_gpu_probe_bc_sample(), 0);
    assert!(take_frame().is_empty(), "a refused request encodes nothing");
    assert_eq!(
        __crcbl_web_gpu_probe_bc_sample_state(),
        BC_SAMPLE_UNSUPPORTED
    );
    assert_eq!(__crcbl_web_gpu_probe_bc_sample_bytes_len(), 0);
}

/// **One export, a whole frame**: the compressed source and its view, the
/// target and its view, the two buffers, the sampler, the layout and the
/// group built against it, the module, the pipeline layout and the pipeline,
/// the upload write and copy, a pass that binds the group and draws, the
/// copy out and the readback — then the answer reaching the bytes exports.
///
/// The source's *format* and the upload copy's *pitch* are read out of the
/// frame rather than only the command names: this group is group AJ's frame
/// with those two things changed, so a frame that lost either has the same
/// names in the same order and replays to a picture group AJ already proves.
/// A `cargo test` has no `navigator.gpu`, so the replayer is stood in for by
/// a `ReplyWriter` — which is why this proves the state machine and the
/// browser gate proves the decoded block.
#[test]
fn the_bc_sample_export_encodes_the_block_upload_and_the_sampling_pass() {
    grant(&granted("has block compression"));
    assert_eq!(__crcbl_web_gpu_probe_device(), 1);
    assert_eq!(take_frame().len(), 1);
    let mut replies = ReplyWriter::new();
    replies.device(
        1,
        &DeviceCaps {
            features: Features::COMPUTE | Features::TEXTURE_COMPRESSION_BC,
            ..device_caps()
        },
    );
    deliver(replies.bytes());
    assert_eq!(__crcbl_web_gpu_probe_device_state(), DEVICE_OPENED);

    assert_eq!(__crcbl_web_gpu_probe_bc_sample_supported(), 1);
    assert_eq!(__crcbl_web_gpu_probe_bc_sample(), 1);
    let frame = take_frame();
    let names: Vec<&str> = frame.iter().map(Command::name).collect();
    assert_eq!(
        names,
        vec![
            "CreateImage",
            "CreateImageView",
            "CreateImage",
            "CreateImageView",
            "CreateBuffer",
            "CreateBuffer",
            "CreateSampler",
            "CreateBindGroupLayout",
            "CreateBindGroup",
            "CreateShaderModule",
            "CreatePipelineLayout",
            "CreateGraphicsPipeline",
            "WriteBuffer",
            "CreateCommandEncoder",
            "CopyBufferToImage",
            "BeginRenderPass",
            "BindGraphicsPipeline",
            "BindGroup",
            "Draw",
            "EndRenderPass",
            "CopyImageToBuffer",
            "Finish",
            "Submit",
            "RequestReadback",
        ],
        "the blocks reach the source before the pass that samples it, and the target is \
         copied out after"
    );
    // The source is compressed, and at an extent a block divides.
    assert!(frame.contains(&Command::CreateImage {
        image: PROBE_BC_SAMPLE_SOURCE_IMAGE,
        label: Some("crcbl-webgpu bc-sample source image".into()),
        image_type: ImageType::D2,
        extent: Extent3d::d2(PROBE_BC_SAMPLE_SOURCE_SIZE, PROBE_BC_SAMPLE_SOURCE_SIZE),
        format: Format::Bc1RgbaUnorm,
        mip_levels: 1,
        samples: 1,
        usage: ImageUsage::TRANSFER_DST | ImageUsage::SAMPLED,
    }));
    // And the upload names the padded block pitch rather than a tight row.
    assert!(frame.contains(&Command::CopyBufferToImage {
        copy: probe_bc_sample_upload_copy(),
    }));
    assert!(frame.contains(&Command::BindGroup {
        slot: 0,
        group: PROBE_BC_SAMPLE_BIND_GROUP,
        dynamic_offsets: Vec::new(),
        layout: PROBE_BC_SAMPLE_PIPELINE_LAYOUT,
    }));
    assert!(frame.contains(&Command::Draw {
        vertices: 0..PROBE_TEXTURE_SAMPLE_CORNERS,
        instances: 0..1,
    }));
    assert_eq!(__crcbl_web_gpu_probe_bc_sample_state(), BC_SAMPLE_REQUESTED);

    // The poll, and the answer that resolves it.
    assert_eq!(__crcbl_web_gpu_probe_bc_sample_poll(), 1);
    assert_eq!(__crcbl_web_gpu_probe_bc_sample_state(), BC_SAMPLE_WAITING);
    // The grant and the device request spent sequences 0 and 1, so the frame
    // above occupies the next `frame.len()` and the poll follows it.
    let poll_sequence = 2 + frame.len() as u64;
    assert_eq!(
        take_frame(),
        vec![Command::PollReadback {
            readback: PROBE_BC_SAMPLE_READBACK,
        }]
    );
    // A target whose four quadrants are the four endpoints — what a browser
    // that decoded the blocks correctly hands back.
    let size = PROBE_TEXTURE_SAMPLE_SIZE as usize;
    let mut bytes: Vec<u8> = Vec::with_capacity(size * size * 4);
    for row in 0..size {
        for column in 0..size {
            bytes.extend_from_slice(match (row < size / 2, column < size / 2) {
                (true, true) => &PROBE_BC_SAMPLE_TOP_LEFT_BYTES,
                (true, false) => &PROBE_BC_SAMPLE_TOP_RIGHT_BYTES,
                (false, true) => &PROBE_BC_SAMPLE_BOTTOM_LEFT_BYTES,
                (false, false) => &PROBE_BC_SAMPLE_BOTTOM_RIGHT_BYTES,
            });
        }
    }
    let mut replies = ReplyWriter::new();
    replies.readback_ready(poll_sequence, PROBE_BC_SAMPLE_READBACK, &bytes);
    deliver(replies.bytes());
    assert_eq!(__crcbl_web_gpu_probe_bc_sample_state(), BC_SAMPLE_READY);
    assert_eq!(
        u64::from(__crcbl_web_gpu_probe_bc_sample_bytes_len()),
        PROBE_TEXTURE_SAMPLE_BLOCK_BYTES
    );
    let ptr = __crcbl_web_gpu_probe_bc_sample_bytes_ptr();
    assert!(!ptr.is_null());
    // SAFETY: the length above is the probe's own, and nothing has called
    // back into wasm since it was read.
    let read =
        unsafe { core::slice::from_raw_parts(ptr, PROBE_TEXTURE_SAMPLE_BLOCK_BYTES as usize) };
    // The first texel of each quadrant — the four corners the gate reads.
    let midpoint = size / 2 * 4;
    let half = size * size / 2 * 4;
    assert_eq!(&read[..4], &PROBE_BC_SAMPLE_TOP_LEFT_BYTES);
    assert_eq!(
        &read[midpoint..midpoint + 4],
        &PROBE_BC_SAMPLE_TOP_RIGHT_BYTES
    );
    assert_eq!(&read[half..half + 4], &PROBE_BC_SAMPLE_BOTTOM_LEFT_BYTES);
    assert_eq!(
        &read[half + midpoint..half + midpoint + 4],
        &PROBE_BC_SAMPLE_BOTTOM_RIGHT_BYTES
    );
}

/// **A device has to have opened first**, the readback probe's ordering
/// rule: every command the frame carries is a device method.
#[test]
fn a_bc_sample_request_before_a_device_opens_is_refused_and_encodes_nothing() {
    assert_eq!(__crcbl_web_gpu_probe_bc_sample(), 0);
    assert_eq!(__crcbl_web_gpu_stream_len(), 0);
    assert_eq!(__crcbl_web_gpu_probe_bc_sample_state(), BC_SAMPLE_UNASKED);
}

/// The BC probe's `Failed` reaches the ABI: the state export answers
/// [`BC_SAMPLE_FAILED`] and the reason exports carry the browser's own
/// words.
#[test]
fn the_bc_sample_failure_reaches_the_state_and_reason_exports() {
    PROBE.with(|probe| {
        probe.borrow_mut().bc_sample = GatedReadbackState::Active(ReadbackState::Failed {
            reason: "AbortError: Failed to execute 'mapAsync': the buffer was destroyed".to_owned(),
        });
    });
    assert_eq!(__crcbl_web_gpu_probe_bc_sample_state(), BC_SAMPLE_FAILED);
    assert_eq!(
        export_reason(
            __crcbl_web_gpu_probe_bc_sample_reason_ptr,
            __crcbl_web_gpu_probe_bc_sample_reason_len,
        ),
        "AbortError: Failed to execute 'mapAsync': the buffer was destroyed"
    );
}
