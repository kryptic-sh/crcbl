//! Round-trip encoding tests for buffers, surfaces, images, views, and samplers.

use crcbl_hal::{
    BufferDesc, BufferUsage, CompareOp, Extent3d, FilterMode, Format, ImageAspect, ImageDesc,
    ImageSubresourceRange, ImageType, ImageUsage, ImageViewDesc, ImageViewType, MemoryLocation,
    SamplerAddressMode, SamplerDesc, ShaderStages,
};
use crcbl_webgpu::{Command, DecodeError, StreamReader, StreamWriter, decode_stream, tag};

use crate::corpus::{encode_all, handle};

// ── Round trips ───────────────────────────────────────────────────────────────

#[test]
fn every_command_shape_survives_a_round_trip_field_for_field() {
    let (stream, expected) = encode_all();
    let decoded = decode_stream(stream.bytes()).expect("a stream this crate wrote decodes");
    assert_eq!(decoded, expected);
}

#[test]
fn a_stream_holding_no_commands_is_a_header_and_decodes_to_nothing() {
    let stream = StreamWriter::new();
    assert_eq!(stream.bytes().len(), tag::HEADER_BYTES);
    assert_eq!(decode_stream(stream.bytes()), Ok(Vec::new()));
}

#[test]
fn sequence_numbers_count_from_the_header_and_carry_across_a_clear() {
    let mut stream = StreamWriter::new();
    assert_eq!(stream.base_sequence(), 0);
    let first = stream.draw(0..3, 0..1);
    let second = stream.draw(0..6, 0..2);
    assert_eq!((first, second), (0, 1));

    // What the reader recovers must be what the writer handed the caller: this
    // is the whole of the attribution story, since nothing per command is on
    // the wire.
    let mut reader = StreamReader::new(stream.bytes()).expect("the header is this crate's");
    assert_eq!(reader.base_sequence(), 0);
    let sequences: Vec<u64> = std::iter::from_fn(|| reader.next_command())
        .map(|next| next.expect("a stream this crate wrote decodes").0)
        .collect();
    assert_eq!(sequences, vec![first, second]);

    // A cleared buffer is a fresh header, and the counter does not restart: an
    // error raised by a replayed command surfaces a frame or more after the
    // frame that encoded it.
    stream.clear();
    assert_eq!(stream.bytes().len(), tag::HEADER_BYTES);
    assert_eq!(stream.base_sequence(), 2);
    let third = stream.draw(0..9, 0..3);
    assert_eq!(third, 2);

    let mut reader = StreamReader::new(stream.bytes()).expect("the header is this crate's");
    assert_eq!(reader.base_sequence(), 2);
    let (sequence, command) = reader
        .next_command()
        .expect("one command was encoded")
        .expect("a stream this crate wrote decodes");
    assert_eq!(sequence, third);
    assert_eq!(
        command,
        Command::Draw {
            vertices: 0..9,
            instances: 0..3
        }
    );
}

/// The argument `docs/browser.md` calls the one most easily
/// dropped: `bind_group` and `push_constants` both take the pipeline layout
/// *last*, after a variable-length field.
#[test]
fn the_pipeline_layout_that_comes_last_is_on_the_wire_and_not_confused_with_the_group() {
    let group = handle(1, 2);
    let layout = handle(3, 4);
    let mut stream = StreamWriter::new();
    stream.bind_group(0, group, &[7], layout);
    stream.push_constants(ShaderStages::COMPUTE, 0, &[9], layout);

    let decoded = decode_stream(stream.bytes()).expect("a stream this crate wrote decodes");
    match &decoded[0] {
        Command::BindGroup {
            group: g,
            layout: l,
            ..
        } => {
            assert_eq!(*g, group);
            assert_eq!(*l, layout);
            assert_ne!(
                g.to_bits(),
                l.to_bits(),
                "the test would not notice a swap otherwise"
            );
        }
        other => panic!("expected BindGroup, got {}", other.name()),
    }
    match &decoded[1] {
        Command::PushConstants { layout: l, .. } => assert_eq!(*l, layout),
        other => panic!("expected PushConstants, got {}", other.name()),
    }
}

/// `Some("")` means present and empty; `None` means absent. Conflating them is
/// how a truncated file turns into "this backend does not get WGSL" once the
/// shader-module command lands.
#[test]
fn an_empty_label_is_not_an_absent_one() {
    let mut empty = StreamWriter::new();
    empty.create_buffer(
        handle(1, 1),
        &BufferDesc {
            label: Some(""),
            size: 4,
            usage: BufferUsage::UNIFORM,
            memory: MemoryLocation::HostUpload,
        },
    );
    let mut absent = StreamWriter::new();
    absent.create_buffer(
        handle(1, 1),
        &BufferDesc {
            label: None,
            size: 4,
            usage: BufferUsage::UNIFORM,
            memory: MemoryLocation::HostUpload,
        },
    );

    assert_ne!(empty.bytes(), absent.bytes());
    let empty = decode_stream(empty.bytes()).expect("a stream this crate wrote decodes");
    let absent = decode_stream(absent.bytes()).expect("a stream this crate wrote decodes");
    match (&empty[0], &absent[0]) {
        (
            Command::CreateBuffer { label: empty, .. },
            Command::CreateBuffer { label: absent, .. },
        ) => {
            assert_eq!(empty.as_deref(), Some(""));
            assert_eq!(*absent, None);
        }
        _ => panic!("expected two CreateBuffers"),
    }
}

/// **The canvas key is a field of its own and not a second handle.** The surface
/// pair is one method away from the buffer pair in the writer, so the mistake it
/// invites is a body copied across with the trailing `u32` dropped or written
/// where the handle goes. The numbers below are chosen so neither survives: the
/// key differs from both halves of every handle here, so a transposition changes
/// the decoded value rather than reproducing it.
#[test]
fn a_surface_carries_its_canvas_key_as_well_as_its_handle() {
    let surface = handle(51, 52);
    let canvas_id = 53;
    let mut stream = StreamWriter::new();
    stream.create_surface(surface, canvas_id);
    stream.destroy_surface(handle(54, 55));

    assert_eq!(
        decode_stream(stream.bytes()),
        Ok(vec![
            Command::CreateSurface { surface, canvas_id },
            Command::DestroySurface {
                surface: handle(54, 55)
            },
        ])
    );
    assert!(
        ![surface.index(), surface.generation()].contains(&canvas_id),
        "the test would not notice the key written over a handle half otherwise"
    );
}

/// **An image's seven descriptor fields all cross, in the descriptor's order.**
///
/// The round trip over the corpus says the whole set survives; what this says is
/// that no two of them can be swapped without the decode changing, which a round
/// trip over equal values would not. Every number below is distinct, and the
/// assertions at the end are what state that out loud rather than leaving it to
/// the reader to notice.
#[test]
fn an_image_carries_every_field_of_its_descriptor_in_the_descriptors_order() {
    let image = handle(5, 6);
    let desc = ImageDesc {
        label: Some("depth pyramid"),
        image_type: ImageType::D3,
        extent: Extent3d {
            width: 1024,
            height: 512,
            depth_or_layers: 32,
        },
        format: Format::R32Float,
        mip_levels: 10,
        samples: 2,
        usage: ImageUsage::STORAGE | ImageUsage::SAMPLED,
    };
    let mut stream = StreamWriter::new();
    stream.create_image(image, &desc);
    stream.destroy_image(handle(7, 8));

    assert_eq!(
        decode_stream(stream.bytes()),
        Ok(vec![
            Command::CreateImage {
                image,
                label: Some("depth pyramid".into()),
                image_type: desc.image_type,
                extent: desc.extent,
                format: desc.format,
                mip_levels: desc.mip_levels,
                samples: desc.samples,
                usage: desc.usage,
            },
            Command::DestroyImage {
                image: handle(7, 8)
            },
        ])
    );

    let mut sorted = vec![
        desc.extent.width,
        desc.extent.height,
        desc.extent.depth_or_layers,
        desc.mip_levels,
        desc.samples,
    ];
    let count = sorted.len();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(
        sorted.len(),
        count,
        "two of the image's numbers are equal, so the test would not notice them swapped"
    );
}

/// The same claim for a view, plus the one an image cannot make: **two handles
/// cross and they mean opposite things.** `view` is the id being filled in and
/// `image` the id being read, so a body that transposed them would create the
/// view at the image's id and leave the real one empty.
#[test]
fn an_image_view_carries_two_handles_that_are_not_interchangeable() {
    let view = handle(9, 10);
    let image = handle(11, 12);
    let desc = ImageViewDesc {
        label: None,
        image,
        view_type: ImageViewType::CubeArray,
        format: Format::Bgra8Unorm,
        range: ImageSubresourceRange {
            aspect: ImageAspect::COLOR,
            base_mip: 1,
            mip_count: 2,
            base_layer: 3,
            layer_count: ImageSubresourceRange::ALL,
        },
    };
    let mut stream = StreamWriter::new();
    stream.create_image_view(view, &desc);
    stream.destroy_image_view(handle(13, 14));

    assert_eq!(
        decode_stream(stream.bytes()),
        Ok(vec![
            Command::CreateImageView {
                view,
                label: None,
                image,
                view_type: desc.view_type,
                format: desc.format,
                range: desc.range,
            },
            Command::DestroyImageView {
                view: handle(13, 14)
            },
        ])
    );
    assert_ne!(
        view.to_bits(),
        image.to_bits(),
        "the test would not notice the two handles swapped otherwise"
    );
}

/// A sampler with no label, so every field below sits at a fixed offset. The
/// values differ from each other in every position a neighbour could be read
/// from; the tests that use it say which pair each one pins.
fn probe_sampler() -> SamplerDesc<'static> {
    SamplerDesc {
        label: None,
        mag_filter: FilterMode::Linear,
        min_filter: FilterMode::Nearest,
        mip_filter: FilterMode::Nearest,
        address_mode: [
            SamplerAddressMode::Repeat,
            SamplerAddressMode::MirrorRepeat,
            SamplerAddressMode::ClampToBorder,
        ],
        lod_min: 0.5,
        lod_max: 12.25,
        anisotropy: 4.5,
        compare: Some(CompareOp::Greater),
    }
}

/// Where each field of an unlabelled `create_sampler` body starts: the tag, the
/// handle and the absent label's presence byte come first.
const SAMPLER_MAG_AT: usize = tag::HEADER_BYTES + 1 + 8 + 1;
/// The first of the three address bytes, behind the three filter bytes.
const SAMPLER_ADDRESS_AT: usize = SAMPLER_MAG_AT + 3;
/// `lod_min`, behind the three address bytes.
const SAMPLER_LOD_MIN_AT: usize = SAMPLER_ADDRESS_AT + 3;
/// `compare`'s presence byte, behind the three floats.
const SAMPLER_COMPARE_AT: usize = SAMPLER_LOD_MIN_AT + 4 + 4 + 4;

/// **A sampler's nine descriptor fields all cross, in the descriptor's order**,
/// and this is the command where that claim is worth the most: `mag`, `min` and
/// `mip` are three identically typed bytes in a row and `address_mode` is three
/// more, so six of the nine fields are a byte each and could hold each other's
/// values.
///
/// The round trip over the corpus says the whole set survives; what this says is
/// that no two of them can be swapped without the decode changing. The
/// assertions at the end are what state that out loud rather than leaving it to
/// a reader to notice — with only two `FilterMode` variants the trio cannot be
/// all-distinct, so what is pinned is that `mag` differs from both of the
/// others, and the corpus carries the two commands that pin `min` against `mip`.
#[test]
fn a_sampler_carries_every_field_of_its_descriptor_in_the_descriptors_order() {
    let sampler = handle(5, 6);
    let desc = probe_sampler();
    let mut stream = StreamWriter::new();
    stream.create_sampler(sampler, &desc);
    stream.destroy_sampler(handle(7, 8));

    assert_eq!(
        decode_stream(stream.bytes()),
        Ok(vec![
            Command::CreateSampler {
                sampler,
                label: None,
                mag_filter: desc.mag_filter,
                min_filter: desc.min_filter,
                mip_filter: desc.mip_filter,
                address_mode: desc.address_mode,
                lod_min: desc.lod_min,
                lod_max: desc.lod_max,
                anisotropy: desc.anisotropy,
                compare: desc.compare,
            },
            Command::DestroySampler {
                sampler: handle(7, 8)
            },
        ])
    );

    assert_ne!(
        desc.mag_filter, desc.min_filter,
        "the test would not notice mag and min swapped otherwise"
    );
    assert_ne!(
        desc.mag_filter, desc.mip_filter,
        "the test would not notice mag and mip swapped otherwise"
    );
    let [u, v, w] = desc.address_mode;
    assert!(
        u != v && v != w && u != w,
        "two of U, V and W are equal, so the test would not notice them swapped"
    );
    let mut floats = vec![
        desc.lod_min.to_bits(),
        desc.lod_max.to_bits(),
        desc.anisotropy.to_bits(),
    ];
    floats.sort_unstable();
    floats.dedup();
    assert_eq!(
        floats.len(),
        3,
        "two of the sampler's floats are equal, so the test would not notice them swapped"
    );
}

/// **The floats survive bit for bit, and one of them is not a short decimal.**
///
/// `0.1` is not representable in binary at all: the nearest `f32` is
/// `0.100000001490116119384765625`, so an encoding that went through a decimal
/// string — or that widened to `f64` and narrowed back through a different
/// rounding — lands on a neighbouring value. Comparing with `==` would not see
/// every such slip, because two `f32`s that differ in the last bit still compare
/// unequal but a `f64` round trip can land back on the same `f32`; comparing
/// `to_bits` is what makes this about the bytes.
#[test]
fn a_samplers_floats_survive_bit_for_bit_including_one_no_short_decimal_names() {
    let desc = SamplerDesc {
        lod_min: 0.1,
        lod_max: 1.0 / 3.0,
        anisotropy: core::f32::consts::PI,
        ..probe_sampler()
    };
    let mut stream = StreamWriter::new();
    stream.create_sampler(handle(1, 1), &desc);

    match &decode_stream(stream.bytes()).expect("a stream this crate wrote decodes")[0] {
        Command::CreateSampler {
            lod_min,
            lod_max,
            anisotropy,
            ..
        } => {
            assert_eq!(lod_min.to_bits(), desc.lod_min.to_bits());
            assert_eq!(lod_max.to_bits(), desc.lod_max.to_bits());
            assert_eq!(anisotropy.to_bits(), desc.anisotropy.to_bits());
        }
        other => panic!("expected CreateSampler, got {}", other.name()),
    }

    // …and the bytes are the little-endian bit pattern, which is the house rule
    // the header of `crate::tag` states and the thing a decimal encoding would
    // fail even though it round-tripped through this crate's own reader.
    let bytes = stream.bytes();
    assert_eq!(
        &bytes[SAMPLER_LOD_MIN_AT..SAMPLER_LOD_MIN_AT + 4],
        &desc.lod_min.to_le_bytes(),
    );
    assert_ne!(
        f64::from(desc.lod_min).to_bits(),
        0.1_f64.to_bits(),
        "the value under test has to be one no short decimal names, or an \
         encoding that went through one would pass this test"
    );
}

/// **`lod_max`'s `f32::MAX` crosses as itself and is not resolved here.**
///
/// It is [`SamplerDesc::default`]'s "no limit", and the sentinel rule in
/// `docs/browser.md` is that a sentinel is a value the seam
/// defines and that an encoder resolving one is answering a question only the
/// replayer has the information to answer. So this asserts the four bytes on the
/// wire rather than the decoded value alone: a writer that turned the sentinel
/// into WebGPU's own `lodMaxClamp` default — a *number*, not "the rest" —
/// would still round-trip through this crate's reader and would silently change
/// which mips every sampler in the engine can reach.
#[test]
fn the_no_limit_sentinel_in_lod_max_crosses_as_itself_rather_than_being_resolved() {
    let desc = SamplerDesc {
        lod_max: f32::MAX,
        ..probe_sampler()
    };
    assert_eq!(
        desc.lod_max.to_bits(),
        SamplerDesc::default().lod_max.to_bits(),
        "the sentinel under test is the one the seam's own default carries"
    );

    let mut stream = StreamWriter::new();
    stream.create_sampler(handle(1, 1), &desc);

    let at = SAMPLER_LOD_MIN_AT + 4;
    assert_eq!(
        &stream.bytes()[at..at + 4],
        &f32::MAX.to_le_bytes(),
        "the encoder resolved the sentinel instead of carrying it"
    );
    match &decode_stream(stream.bytes()).expect("a stream this crate wrote decodes")[0] {
        Command::CreateSampler { lod_max, .. } => {
            assert_eq!(lod_max.to_bits(), f32::MAX.to_bits());
        }
        other => panic!("expected CreateSampler, got {}", other.name()),
    }
}

/// **An absent comparison is not a present one**, which is the optional-field
/// rule for the first optional *enum* on this stream.
///
/// `CompareOp::Never` is the trap: it is the code `0x00`, so a decoder that read
/// the presence byte as the code — or an encoder that spent a reserved code on
/// "absent" instead of a byte — would turn "no comparison" into "a comparison
/// that always fails", which is a shadow sampler that returns zero everywhere.
#[test]
fn an_absent_comparison_is_distinguishable_from_a_present_one() {
    let mut absent = StreamWriter::new();
    absent.create_sampler(
        handle(1, 1),
        &SamplerDesc {
            compare: None,
            ..probe_sampler()
        },
    );
    let mut never = StreamWriter::new();
    never.create_sampler(
        handle(1, 1),
        &SamplerDesc {
            compare: Some(CompareOp::Never),
            ..probe_sampler()
        },
    );
    assert_ne!(absent.bytes(), never.bytes());

    let absent = decode_stream(absent.bytes()).expect("a stream this crate wrote decodes");
    let never = decode_stream(never.bytes()).expect("a stream this crate wrote decodes");
    match (&absent[0], &never[0]) {
        (
            Command::CreateSampler {
                compare: absent, ..
            },
            Command::CreateSampler { compare: never, .. },
        ) => {
            assert_eq!(*absent, None);
            assert_eq!(*never, Some(CompareOp::Never));
        }
        _ => panic!("expected two CreateSamplers"),
    }

    // The absent one is a byte shorter, which is what says the code is not
    // written when there is nothing to write.
    let mut short = StreamWriter::new();
    short.create_sampler(
        handle(1, 1),
        &SamplerDesc {
            compare: None,
            ..probe_sampler()
        },
    );
    assert_eq!(short.bytes().len(), SAMPLER_COMPARE_AT + 1);
}

/// A filter, address or comparison code no variant claims is an error rather
/// than the neighbour one byte away — the rule `tag::filter_mode_from_code`,
/// `tag::sampler_address_mode_from_code` and `tag::compare_op_from_code` state,
/// seen through a whole command.
#[test]
fn a_sampler_code_no_variant_claims_is_refused_rather_than_folded_into_a_neighbour() {
    let mut stream = StreamWriter::new();
    stream.create_sampler(handle(1, 1), &probe_sampler());
    let whole = stream.bytes().to_vec();

    for (at, field) in [
        (SAMPLER_MAG_AT, "SamplerDesc::mag_filter"),
        (SAMPLER_MAG_AT + 1, "SamplerDesc::min_filter"),
        (SAMPLER_MAG_AT + 2, "SamplerDesc::mip_filter"),
    ] {
        let mut bytes = whole.clone();
        bytes[at] = 0x7F;
        assert_eq!(
            decode_stream(&bytes),
            Err(DecodeError::InvalidEnum { field, code: 0x7F }),
        );
    }

    // All three address bytes are one field, so all three name it — what the
    // sweep pins is that each is read rather than one being read three times.
    for offset in 0..3 {
        let mut bytes = whole.clone();
        bytes[SAMPLER_ADDRESS_AT + offset] = 0x7F;
        assert_eq!(
            decode_stream(&bytes),
            Err(DecodeError::InvalidEnum {
                field: "SamplerDesc::address_mode",
                code: 0x7F,
            }),
            "address byte {offset} is not read"
        );
    }

    // The presence byte and the code behind it are separate refusals, and both
    // name the field: a byte that is neither presence value is not a comparison
    // this build has never heard of.
    let mut bytes = whole.clone();
    bytes[SAMPLER_COMPARE_AT] = 2;
    assert_eq!(
        decode_stream(&bytes),
        Err(DecodeError::InvalidEnum {
            field: "SamplerDesc::compare",
            code: 2,
        })
    );
    let mut bytes = whole.clone();
    bytes[SAMPLER_COMPARE_AT + 1] = 0x7F;
    assert_eq!(
        decode_stream(&bytes),
        Err(DecodeError::InvalidEnum {
            field: "SamplerDesc::compare",
            code: 0x7F,
        })
    );

    // …and the code one past the last claimed one, which is where an off-by-one
    // in either table lands and where `0x7F` never would.
    let mut bytes = whole.clone();
    bytes[SAMPLER_MAG_AT] = tag::FILTER_MODE_LINEAR + 1;
    assert!(matches!(
        decode_stream(&bytes),
        Err(DecodeError::InvalidEnum {
            field: "SamplerDesc::mag_filter",
            ..
        })
    ));
    let mut bytes = whole.clone();
    bytes[SAMPLER_ADDRESS_AT] = tag::SAMPLER_ADDRESS_CLAMP_TO_BORDER + 1;
    assert!(matches!(
        decode_stream(&bytes),
        Err(DecodeError::InvalidEnum {
            field: "SamplerDesc::address_mode",
            ..
        })
    ));
    let mut bytes = whole;
    bytes[SAMPLER_COMPARE_AT + 1] = tag::COMPARE_OP_ALWAYS + 1;
    assert!(matches!(
        decode_stream(&bytes),
        Err(DecodeError::InvalidEnum {
            field: "SamplerDesc::compare",
            ..
        })
    ));
}
