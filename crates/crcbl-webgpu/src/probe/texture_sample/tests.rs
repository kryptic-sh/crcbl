use super::shim::{
    __crcbl_web_gpu_probe_texture_sample, __crcbl_web_gpu_probe_texture_sample_bytes_len,
    __crcbl_web_gpu_probe_texture_sample_bytes_ptr, __crcbl_web_gpu_probe_texture_sample_poll,
    __crcbl_web_gpu_probe_texture_sample_reason_len,
    __crcbl_web_gpu_probe_texture_sample_reason_ptr, __crcbl_web_gpu_probe_texture_sample_state,
};
use super::*;
use crate::probe::PROBE;
use crate::probe::tests::{deliver, export_reason, open_device, take_frame};
use crate::web::shim::__crcbl_web_gpu_stream_len;
use crate::{Command, ReplyWriter};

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
