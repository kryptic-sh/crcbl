use crcbl_hal::DeviceCaps;

use super::shim::{
    __crcbl_web_gpu_probe_bc_sample, __crcbl_web_gpu_probe_bc_sample_bytes_len,
    __crcbl_web_gpu_probe_bc_sample_bytes_ptr, __crcbl_web_gpu_probe_bc_sample_poll,
    __crcbl_web_gpu_probe_bc_sample_reason_len, __crcbl_web_gpu_probe_bc_sample_reason_ptr,
    __crcbl_web_gpu_probe_bc_sample_state, __crcbl_web_gpu_probe_bc_sample_supported,
};
use super::*;
use crate::probe::shim::{__crcbl_web_gpu_probe_device, __crcbl_web_gpu_probe_device_state};
use crate::probe::tests::{
    deliver, device_caps, export_reason, grant, granted, open_device, take_frame,
};
use crate::probe::{
    DEVICE_OPENED, PROBE, PROBE_TEXTURE_SAMPLE_CLEAR_BYTES, PROBE_TEXTURE_SAMPLE_SAMPLER,
    PROBE_TEXTURE_SAMPLE_SOURCE_IMAGE,
};
use crate::web::shim::__crcbl_web_gpu_stream_len;
use crate::{Command, ReplyWriter};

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
/// [`PROBE_TEXTURE_SAMPLE_TOP_LEFT_BYTES`](crate::probe::PROBE_TEXTURE_SAMPLE_TOP_LEFT_BYTES)'s rule cannot hold here and a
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
