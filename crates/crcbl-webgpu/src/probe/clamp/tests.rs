use crcbl_hal::DeviceCaps;

use super::shim::{
    __crcbl_web_gpu_probe_clamp, __crcbl_web_gpu_probe_clamp_bytes_len,
    __crcbl_web_gpu_probe_clamp_bytes_ptr, __crcbl_web_gpu_probe_clamp_poll,
    __crcbl_web_gpu_probe_clamp_reason_len, __crcbl_web_gpu_probe_clamp_reason_ptr,
    __crcbl_web_gpu_probe_clamp_state, __crcbl_web_gpu_probe_clamp_supported,
};
use super::*;
use crate::probe::shim::{__crcbl_web_gpu_probe_device, __crcbl_web_gpu_probe_device_state};
use crate::probe::tests::{
    deliver, device_caps, export_reason, grant, granted, open_device, take_frame, wgsl_colour,
};
use crate::probe::{DEVICE_OPENED, PROBE, PROBE_DISPATCH_INDIRECT_HOST_BUFFER};
use crate::{Command, ReplyWriter};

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
