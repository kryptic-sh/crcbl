mod drift;

use crcbl_hal::{AdapterId, AdapterInfo, BackendKind, DeviceCaps, DeviceType, Format, Limits};

use super::shim::{
    __crcbl_web_gpu_probe_adapters, __crcbl_web_gpu_probe_bc_sample,
    __crcbl_web_gpu_probe_bc_sample_bytes_len, __crcbl_web_gpu_probe_bc_sample_bytes_ptr,
    __crcbl_web_gpu_probe_bc_sample_poll, __crcbl_web_gpu_probe_bc_sample_reason_len,
    __crcbl_web_gpu_probe_bc_sample_reason_ptr, __crcbl_web_gpu_probe_bc_sample_state,
    __crcbl_web_gpu_probe_bc_sample_supported, __crcbl_web_gpu_probe_device,
    __crcbl_web_gpu_probe_device_state, __crcbl_web_gpu_probe_first_instance,
    __crcbl_web_gpu_probe_first_instance_bytes_len, __crcbl_web_gpu_probe_first_instance_bytes_ptr,
    __crcbl_web_gpu_probe_first_instance_poll, __crcbl_web_gpu_probe_first_instance_reason_len,
    __crcbl_web_gpu_probe_first_instance_reason_ptr, __crcbl_web_gpu_probe_first_instance_state,
    __crcbl_web_gpu_probe_first_instance_supported, __crcbl_web_gpu_probe_parity,
    __crcbl_web_gpu_probe_parity_checked, __crcbl_web_gpu_probe_parity_failures_len,
    __crcbl_web_gpu_probe_parity_failures_ptr, __crcbl_web_gpu_probe_parity_held,
    __crcbl_web_gpu_probe_parity_report_len, __crcbl_web_gpu_probe_parity_report_ptr,
    __crcbl_web_gpu_probe_state, __crcbl_web_gpu_probe_text_len, __crcbl_web_gpu_probe_text_ptr,
    __crcbl_web_gpu_probe_texture_sample, __crcbl_web_gpu_probe_texture_sample_bytes_len,
    __crcbl_web_gpu_probe_texture_sample_bytes_ptr, __crcbl_web_gpu_probe_texture_sample_poll,
    __crcbl_web_gpu_probe_texture_sample_reason_len,
    __crcbl_web_gpu_probe_texture_sample_reason_ptr, __crcbl_web_gpu_probe_texture_sample_state,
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

/// How a probe spells one `Rgba8Unorm` colour in WGSL: each channel as its
/// byte over the format's maximum, in `r, g, b, a` order.
///
/// Built here from the byte constants rather than copied out of the shader,
/// so the assertions below compare the string with the values the gate reads
/// back instead of with themselves.
pub(in crate::probe) fn wgsl_colour(bytes: [u8; 4]) -> String {
    format!(
        "vec4<f32>({}.0/255.0, {}.0/255.0, {}.0/255.0, {}.0/255.0)",
        bytes[0], bytes[1], bytes[2], bytes[3]
    )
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
pub(in crate::probe) fn export_reason(
    ptr: extern "C" fn() -> *const u8,
    len: extern "C" fn() -> u32,
) -> String {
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
