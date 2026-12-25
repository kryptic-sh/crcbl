use crcbl_hal::DeviceCaps;

use super::shim::{
    __crcbl_web_gpu_probe_first_instance, __crcbl_web_gpu_probe_first_instance_bytes_len,
    __crcbl_web_gpu_probe_first_instance_bytes_ptr, __crcbl_web_gpu_probe_first_instance_poll,
    __crcbl_web_gpu_probe_first_instance_reason_len,
    __crcbl_web_gpu_probe_first_instance_reason_ptr, __crcbl_web_gpu_probe_first_instance_state,
    __crcbl_web_gpu_probe_first_instance_supported,
};
use super::*;
use crate::probe::shim::{__crcbl_web_gpu_probe_device, __crcbl_web_gpu_probe_device_state};
use crate::probe::tests::{
    deliver, device_caps, export_reason, grant, granted, open_device, take_frame, wgsl_colour,
};
use crate::probe::{DEVICE_OPENED, PROBE, PROBE_CLAMP_BUFFER};
use crate::{Command, ReplyWriter};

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
    let decoy = u64::from(PROBE_INDIRECT_DRAW_TIGHT_STRIDE);
    assert_eq!(field(decoy, 0), 0, "the decoy's indexCount draws nothing");
    // And the structure the second draw reads is wholly inside the buffer.
    assert!(
        one + u64::from(PROBE_INDIRECT_DRAW_TIGHT_STRIDE)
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
