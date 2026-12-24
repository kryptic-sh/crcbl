//! Encoding tests for bind-group layouts, bind groups, passes, and device requests.

use crcbl_hal::{
    AdapterId, BindGroupDesc, BindGroupEntry, BindGroupLayoutDesc, BindGroupLayoutEntry,
    BindingFlags, BindingKind, BindingResource, DeviceDesc, Extent3d, Features, Format, ImageDesc,
    ImageSubresourceRange, ImageType, ImageUsage, ImageViewDesc, ImageViewType,
    PassTimestampWrites, SampleType, ShaderStages,
};
use crcbl_webgpu::{Command, DecodeError, StreamWriter, decode_stream, tag};

use crate::corpus::{every_command, handle};

// ── Bind-group layouts ────────────────────────────────────────────────────────

/// A read-only storage buffer visible to the vertex stage — the engine's own
/// vertex-pulling binding, and the entry every test below varies one field of.
fn probe_entry() -> BindGroupLayoutEntry {
    BindGroupLayoutEntry {
        binding: 7,
        visibility: ShaderStages::VERTEX,
        kind: BindingKind::StorageBuffer {
            read_only: true,
            dynamic: false,
            stride: 4,
        },
        count: 1,
        flags: BindingFlags::empty(),
    }
}

/// Encodes one unlabelled layout holding `entries`.
fn layout_of(entries: &[BindGroupLayoutEntry]) -> StreamWriter {
    let mut stream = StreamWriter::new();
    stream.create_bind_group_layout(
        handle(1, 1),
        &BindGroupLayoutDesc {
            label: None,
            entries,
        },
    );
    stream
}

/// The entries' `u32` count in an unlabelled `create_bind_group_layout` body:
/// the tag, the handle and the absent label's presence byte come first.
const LAYOUT_COUNT_AT: usize = tag::HEADER_BYTES + 1 + 8 + 1;
/// The first entry, behind that count.
const LAYOUT_ENTRY_AT: usize = LAYOUT_COUNT_AT + 4;
/// The first entry's `BindingKind` code, behind its `binding` and `visibility`.
const LAYOUT_KIND_AT: usize = LAYOUT_ENTRY_AT + 4 + 4;

/// **A multi-entry layout survives field for field, and a single-entry one would
/// prove none of it.**
///
/// This is the stream's first counted list of *structs*, and the difference from
/// the lists before it is the stride: a reader out by a byte in `dynamic_offsets`
/// runs off the end, and one out by a byte here decodes the next entry out of the
/// middle of this one and answers a layout that is well-formed and describes
/// different resources.
///
/// **What turns it red.** An entry field read in the wrong order — every value
/// below is distinct in the position a neighbour could be read from. A
/// `BindingKind` payload read once and copied — the two `StorageBuffer`s differ
/// in both bools. A list rebuilt from binding numbers rather than kept in slice
/// order — the third assertion is about exactly that, and
/// `docs/browser.md` requires it because a `VARIABLE_COUNT` entry
/// must be *last in the slice* and not merely highest-numbered.
#[test]
fn a_bind_group_layout_carries_a_multi_entry_list_in_the_descriptors_own_order() {
    let entries = [
        BindGroupLayoutEntry {
            binding: 3,
            visibility: ShaderStages::COMPUTE,
            kind: BindingKind::StorageBuffer {
                read_only: false,
                dynamic: true,
                stride: 4,
            },
            count: 1,
            flags: BindingFlags::empty(),
        },
        BindGroupLayoutEntry {
            binding: 1,
            visibility: ShaderStages::VERTEX.union(ShaderStages::FRAGMENT),
            kind: BindingKind::SampledImage {
                view_type: ImageViewType::CubeArray,
                sample_type: SampleType::Depth,
            },
            count: 2,
            flags: BindingFlags::PARTIALLY_BOUND,
        },
        BindGroupLayoutEntry {
            binding: 2,
            visibility: ShaderStages::FRAGMENT,
            kind: BindingKind::Sampler { comparison: true },
            count: 1,
            flags: BindingFlags::empty(),
        },
        probe_entry(),
    ];
    let mut stream = StreamWriter::new();
    stream.create_bind_group_layout(
        handle(5, 6),
        &BindGroupLayoutDesc {
            label: Some("frame"),
            entries: &entries,
        },
    );
    stream.destroy_bind_group_layout(handle(7, 8));

    assert_eq!(
        decode_stream(stream.bytes()),
        Ok(vec![
            Command::CreateBindGroupLayout {
                layout: handle(5, 6),
                label: Some("frame".into()),
                entries: entries.to_vec(),
            },
            Command::DestroyBindGroupLayout {
                layout: handle(7, 8)
            },
        ])
    );

    let bindings: Vec<u32> = entries.iter().map(|entry| entry.binding).collect();
    assert_ne!(
        bindings,
        {
            let mut sorted = bindings.clone();
            sorted.sort_unstable();
            sorted
        },
        "the binding numbers are already ascending, so the test would not notice \
         a decoder that rebuilt the list from them"
    );
    assert!(
        entries.len() > 1,
        "one entry says nothing about a counted list's stride"
    );
}

/// **Two entries differing in exactly one field are two different layouts**, and
/// every field is swept on its own so no one of them can stand for the others.
///
/// A round trip over a list whose entries differ in several fields at once would
/// pass for an encoder that wrote one field and left the rest at whatever the
/// previous entry held. Each case here changes a single field of a single entry
/// and asserts that both the *bytes* and the decode move — the bytes because a
/// dropped field round-trips through a reader that also drops it.
///
/// **What turns it red.** Any field of `BindGroupLayoutEntry` left off the wire.
/// Any `BindingKind` payload byte not written, which the last four cases sweep —
/// `read_only` and `dynamic` are adjacent presence bytes on one variant, and
/// `view_type` and `sample_type` are adjacent code bytes on another.
#[test]
fn two_entries_differing_in_one_field_are_distinguishable_field_by_field() {
    let base = probe_entry();
    let variants = [
        (
            "binding",
            BindGroupLayoutEntry {
                binding: base.binding + 1,
                ..base
            },
        ),
        (
            "visibility",
            BindGroupLayoutEntry {
                visibility: ShaderStages::FRAGMENT,
                ..base
            },
        ),
        (
            "count",
            BindGroupLayoutEntry {
                count: base.count + 1,
                ..base
            },
        ),
        (
            "flags",
            BindGroupLayoutEntry {
                flags: BindingFlags::UPDATE_AFTER_BIND,
                ..base
            },
        ),
        (
            "kind",
            BindGroupLayoutEntry {
                kind: BindingKind::UniformBuffer { dynamic: false },
                ..base
            },
        ),
        (
            "kind::read_only",
            BindGroupLayoutEntry {
                kind: BindingKind::StorageBuffer {
                    read_only: false,
                    dynamic: false,
                    stride: 4,
                },
                ..base
            },
        ),
        (
            "kind::dynamic",
            BindGroupLayoutEntry {
                kind: BindingKind::StorageBuffer {
                    read_only: true,
                    dynamic: true,
                    stride: 4,
                },
                ..base
            },
        ),
        (
            "kind::view_type",
            BindGroupLayoutEntry {
                kind: BindingKind::SampledImage {
                    view_type: ImageViewType::D2Array,
                    sample_type: SampleType::Float,
                },
                ..base
            },
        ),
        (
            "kind::sample_type",
            BindGroupLayoutEntry {
                kind: BindingKind::SampledImage {
                    view_type: ImageViewType::D2Array,
                    sample_type: SampleType::Depth,
                },
                ..base
            },
        ),
        (
            "kind::comparison",
            BindGroupLayoutEntry {
                kind: BindingKind::Sampler { comparison: true },
                ..base
            },
        ),
        // The longest payload on the stream, and the two fields that made it
        // so. Both are swept against a `StorageImage` that differs from the
        // baseline in the code byte as well, which is why the pair is compared
        // against *each other* below.
        (
            "kind::storage_image_view_type",
            BindGroupLayoutEntry {
                kind: BindingKind::StorageImage {
                    read_only: true,
                    view_type: ImageViewType::D2Array,
                    format: Format::Rgba8Unorm,
                },
                ..base
            },
        ),
        (
            "kind::storage_image_format",
            BindGroupLayoutEntry {
                kind: BindingKind::StorageImage {
                    read_only: true,
                    view_type: ImageViewType::D2Array,
                    format: Format::Rgba16Float,
                },
                ..base
            },
        ),
    ];

    let baseline = layout_of(&[base]);
    for (field, variant) in variants {
        assert_ne!(base, variant, "{field}: the pair under test is one value");
        let changed = layout_of(&[variant]);
        assert_ne!(
            baseline.bytes(),
            changed.bytes(),
            "{field} is not on the wire"
        );
        assert_eq!(
            decode_stream(changed.bytes()),
            Ok(vec![Command::CreateBindGroupLayout {
                layout: handle(1, 1),
                label: None,
                entries: vec![variant],
            }]),
            "{field} does not survive the round trip"
        );
    }

    // The two `SampledImage` cases above differ from each other in one field
    // too, which is the pair the sweep against `base` cannot pin: both differ
    // from a `StorageBuffer` in the code byte alone.
    assert_ne!(
        layout_of(&[variants[7].1]).bytes(),
        layout_of(&[variants[8].1]).bytes(),
        "sample_type is not on the wire beside a view_type that did not change"
    );

    // And the same for the pair the storage-texture layout needs, which is the
    // one that would otherwise go unpinned: `format` is the last byte of the
    // longest payload here, so an encoder that stopped after the dimension
    // still differs from `base` and would pass the sweep above.
    assert_ne!(
        layout_of(&[variants[10].1]).bytes(),
        layout_of(&[variants[11].1]).bytes(),
        "a StorageImage's format is not on the wire beside a view_type that did not change"
    );
}

/// **A `BindingKind` code no variant claims is refused**, and this table's fold
/// costs more than any other on the stream: the variants' payloads are different
/// lengths, so a code read as its neighbour leaves the cursor inside the entry
/// and every field after it decodes out of the wrong bytes.
///
/// **What turns it red.** A catch-all arm in `read_binding_kind`. A table with a
/// row too many, which the code one past the last claimed one lands on and which
/// `0xFF` never would.
#[test]
fn a_binding_kind_code_no_variant_claims_is_refused_rather_than_folded_into_a_neighbour() {
    let whole = layout_of(&[probe_entry()]).bytes().to_vec();
    assert_eq!(
        whole[LAYOUT_KIND_AT],
        tag::BINDING_KIND_STORAGE_BUFFER,
        "the offsets this test corrupts have moved"
    );

    for code in [0x7F, tag::BINDING_KIND_CODES] {
        let mut bytes = whole.clone();
        bytes[LAYOUT_KIND_AT] = code;
        assert_eq!(
            decode_stream(&bytes),
            Err(DecodeError::InvalidEnum {
                field: "BindGroupLayoutEntry::kind",
                code: code.into(),
            }),
            "code {code:#04x}"
        );
    }

    // …and the payload behind a claimed code is refused on its own terms: a
    // `bool` is a presence byte, so a third value is an error rather than truth,
    // and the two enum bytes of a `SampledImage` name their own fields.
    let mut bytes = whole.clone();
    bytes[LAYOUT_KIND_AT + 1] = 2;
    assert_eq!(
        decode_stream(&bytes),
        Err(DecodeError::InvalidEnum {
            field: "BindingKind::read_only",
            code: 2,
        })
    );

    let sampled = layout_of(&[BindGroupLayoutEntry {
        kind: BindingKind::SampledImage {
            view_type: ImageViewType::D2,
            sample_type: SampleType::Float,
        },
        ..probe_entry()
    }]);
    let whole = sampled.bytes().to_vec();
    let mut bytes = whole.clone();
    bytes[LAYOUT_KIND_AT + 1] = tag::IMAGE_VIEW_TYPE_D3 + 1;
    assert!(matches!(
        decode_stream(&bytes),
        Err(DecodeError::InvalidEnum {
            field: "BindingKind::view_type",
            ..
        })
    ));
    let mut bytes = whole;
    bytes[LAYOUT_KIND_AT + 2] = tag::SAMPLE_TYPE_UNFILTERABLE_FLOAT + 1;
    assert!(matches!(
        decode_stream(&bytes),
        Err(DecodeError::InvalidEnum {
            field: "BindingKind::sample_type",
            ..
        })
    ));

    // A `StorageImage` is the same shape one byte longer, and the third byte is
    // the one WebGPU cannot default: a `Format` code no variant claims must be
    // an error naming the format rather than a plausible neighbour, because the
    // replayer turns it straight into `GPUStorageTextureBindingLayout.format`.
    let stored = layout_of(&[BindGroupLayoutEntry {
        kind: BindingKind::StorageImage {
            read_only: false,
            view_type: ImageViewType::D2,
            format: Format::Rgba8Unorm,
        },
        ..probe_entry()
    }]);
    let whole = stored.bytes().to_vec();
    let mut bytes = whole.clone();
    bytes[LAYOUT_KIND_AT + 2] = tag::IMAGE_VIEW_TYPE_D3 + 1;
    assert!(matches!(
        decode_stream(&bytes),
        Err(DecodeError::InvalidEnum {
            field: "BindingKind::view_type",
            ..
        })
    ));
    let mut bytes = whole;
    bytes[LAYOUT_KIND_AT + 3] = tag::FORMAT_BC7_RGBA_UNORM_SRGB + 1;
    assert!(matches!(
        decode_stream(&bytes),
        Err(DecodeError::InvalidEnum {
            field: "BindingKind::format",
            ..
        })
    ));
}

/// **The `u32::MAX` count is a sentinel and the encoder does not resolve it**,
/// and neither is any `BindingFlags` bit dropped on the way.
///
/// `BindGroupLayoutEntry::count`'s docs call `u32::MAX` "as many as this device
/// can", resolved through `resolved_count` against a device's own
/// `max_bindless_descriptors` — which is a number **only the far side has**. So
/// this is `lod_max`'s rule again, and the assertion is on the bytes rather than
/// on the decode: a writer that resolved the sentinel to some plausible ceiling
/// would still round-trip through this crate's own reader.
///
/// **What turns it red.** An encoder that clamped the count. One that dropped
/// the flags word because WebGPU has no bindless model — the refusal belongs to
/// the replayer, which can only refuse what it was told, and a layout silently
/// downgraded to one fixed descriptor is what `BindingFlags`'s own docs call
/// reading garbage at index 4097.
#[test]
fn the_bindless_count_sentinel_and_its_flags_cross_verbatim_rather_than_being_resolved() {
    let flags = BindingFlags::VARIABLE_COUNT
        | BindingFlags::PARTIALLY_BOUND
        | BindingFlags::UPDATE_AFTER_BIND;
    let entry = BindGroupLayoutEntry {
        count: u32::MAX,
        flags,
        ..probe_entry()
    };
    let stream = layout_of(&[entry]);
    let bytes = stream.bytes();

    // The count and the flags are the last eight bytes of the body, behind the
    // `StorageBuffer` code, its two presence bytes and its `u32` stride.
    let count_at = LAYOUT_KIND_AT + 1 + 2 + 4;
    assert_eq!(
        &bytes[count_at..count_at + 4],
        &u32::MAX.to_le_bytes(),
        "the encoder resolved the sentinel instead of carrying it"
    );
    assert_eq!(
        &bytes[count_at + 4..count_at + 8],
        &flags.bits().to_le_bytes(),
        "the encoder dropped flags the replayer is the one that must refuse"
    );
    assert_eq!(bytes.len(), count_at + 8, "the entry has grown a field");

    match &decode_stream(bytes).expect("a stream this crate wrote decodes")[0] {
        Command::CreateBindGroupLayout { entries, .. } => {
            assert_eq!(entries[0].count, u32::MAX);
            assert_eq!(entries[0].flags, flags);
        }
        other => panic!("expected CreateBindGroupLayout, got {}", other.name()),
    }

    // …and an ordinary array count is left alone too, which is what says the
    // sentinel is carried rather than that nothing is.
    let fixed = layout_of(&[BindGroupLayoutEntry {
        count: 64,
        ..probe_entry()
    }]);
    assert_eq!(&fixed.bytes()[count_at..count_at + 4], &64u32.to_le_bytes());
}

/// A `ShaderStages` or `BindingFlags` bit no flag claims is refused rather than
/// truncated away — the rule every bitflags field on this stream follows, met by
/// the two words a layout entry carries.
///
/// **What turns it red.** `from_bits_truncate` in either reader. For the
/// visibility that would hand the replayer a binding narrower than the caller
/// declared, and the shader compiled against it would read whatever the slot
/// held; for the flags it is the bindless downgrade `BindingFlags`'s own docs
/// forbid.
#[test]
fn a_visibility_or_binding_flag_bit_no_flag_claims_is_refused_rather_than_dropped() {
    let whole = layout_of(&[probe_entry()]).bytes().to_vec();

    let visibility_at = LAYOUT_ENTRY_AT + 4;
    let mut bytes = whole.clone();
    bytes[visibility_at..visibility_at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(
        decode_stream(&bytes),
        Err(DecodeError::InvalidEnum {
            field: "BindGroupLayoutEntry::visibility",
            code: u32::MAX.into(),
        })
    );

    // One bit past the last claimed one, which is where a table that stopped a
    // stage short lands and where `u32::MAX` would not distinguish itself.
    let unclaimed = ShaderStages::all().bits() | (ShaderStages::all().bits() + 1);
    let mut bytes = whole.clone();
    bytes[visibility_at..visibility_at + 4].copy_from_slice(&unclaimed.to_le_bytes());
    assert!(matches!(
        decode_stream(&bytes),
        Err(DecodeError::InvalidEnum {
            field: "BindGroupLayoutEntry::visibility",
            ..
        })
    ));

    let flags_at = whole.len() - 4;
    let mut bytes = whole;
    bytes[flags_at..flags_at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(
        decode_stream(&bytes),
        Err(DecodeError::InvalidEnum {
            field: "BindGroupLayoutEntry::flags",
            code: u32::MAX.into(),
        })
    );
}

/// **An empty entry list is a layout, and a destroy naming nothing is a
/// command.**
///
/// The zero count is the length a reader most easily treats as "read until
/// something stops you", so the command *after* it is what makes the claim
/// checkable: a reader that consumed one entry anyway would eat the destroy and
/// the buffer would decode one command short.
#[test]
fn an_empty_entry_list_consumes_nothing_and_a_destroy_for_an_unknown_id_decodes() {
    let mut stream = StreamWriter::new();
    stream.create_bind_group_layout(
        handle(1, 1),
        &BindGroupLayoutDesc {
            label: Some(""),
            entries: &[],
        },
    );
    stream.destroy_bind_group_layout(handle(9999, 7));

    assert_eq!(
        decode_stream(stream.bytes()),
        Ok(vec![
            Command::CreateBindGroupLayout {
                layout: handle(1, 1),
                label: Some(String::new()),
                entries: Vec::new(),
            },
            Command::DestroyBindGroupLayout {
                layout: handle(9999, 7)
            },
        ])
    );
}

// ── Bind groups ─────────────────────────────────────────────────────────────

/// Encodes one unlabelled bind group holding `entries` against layout `handle(9,
/// 9)`, with `variable_count`.
fn group_of(entries: &[BindGroupEntry], variable_count: Option<u32>) -> StreamWriter {
    let mut stream = StreamWriter::new();
    stream.create_bind_group(
        handle(1, 1),
        &BindGroupDesc {
            label: None,
            layout: handle(9, 9),
            entries,
            variable_count,
        },
    );
    stream
}

/// The `u32` entry count in an unlabelled `create_bind_group` body: the tag, the
/// group handle, the absent label's presence byte and the layout handle come
/// first.
const GROUP_COUNT_AT: usize = tag::HEADER_BYTES + 1 + 8 + 1 + 8;
/// The first entry, behind that count.
const GROUP_ENTRY_AT: usize = GROUP_COUNT_AT + 4;
/// The first entry's `BindingResource` discriminant, behind `binding` and
/// `array_index`.
const GROUP_RESOURCE_CODE_AT: usize = GROUP_ENTRY_AT + 4 + 4;

/// A buffer entry, so a `Buffer` resource is what `GROUP_RESOURCE_CODE_AT` points
/// at.
fn buffer_entry() -> BindGroupEntry {
    BindGroupEntry {
        binding: 0,
        array_index: 0,
        resource: BindingResource::Buffer {
            buffer: handle(11, 12),
            offset: 256,
            size: 1024,
        },
    }
}

/// **A multi-entry bind group survives field for field, entries carrying all
/// three resource shapes and `variable_count` both ways.**
///
/// This is the second counted list of structs on the stream, and the entries are
/// deeper than a layout's: each carries a [`BindingResource`] whose variants have
/// different-length bodies, so a stride out by a byte decodes the next entry out
/// of the middle of this one.
///
/// **What turns it red.** An entry field read in the wrong order — every value
/// below is distinct in the position a neighbour could be read from. A resource
/// discriminant folded into a neighbour — the three shapes are all present. A
/// list rebuilt from binding numbers rather than kept in slice order, or
/// `array_index` dropped — the last two entries share binding 5 and differ only
/// in `array_index`. `variable_count` dropped — it is `Some` here and `None` in
/// the byte-distinctness test below.
#[test]
fn a_bind_group_carries_a_multi_entry_list_in_the_descriptors_own_order() {
    let entries = [
        buffer_entry(),
        BindGroupEntry {
            binding: 1,
            array_index: 0,
            resource: BindingResource::ImageView(handle(67, 68)),
        },
        BindGroupEntry {
            binding: 2,
            array_index: 0,
            resource: BindingResource::Sampler(handle(83, 84)),
        },
        // The `WHOLE_BUFFER` sentinel: `u64::MAX`, which crosses verbatim.
        BindGroupEntry {
            binding: 3,
            array_index: 0,
            resource: BindingResource::whole_buffer(handle(13, 14)),
        },
        // Two entries sharing a binding number and differing only in
        // `array_index` — the bindless write path, and the pair a decoder that
        // keyed on binding would collapse.
        BindGroupEntry {
            binding: 5,
            array_index: 0,
            resource: BindingResource::ImageView(handle(69, 70)),
        },
        BindGroupEntry {
            binding: 5,
            array_index: 1,
            resource: BindingResource::ImageView(handle(71, 72)),
        },
    ];
    let mut stream = StreamWriter::new();
    stream.create_bind_group(
        handle(5, 6),
        &BindGroupDesc {
            label: Some("material"),
            layout: handle(93, 94),
            entries: &entries,
            variable_count: Some(2),
        },
    );
    stream.destroy_bind_group(handle(7, 8));

    assert_eq!(
        decode_stream(stream.bytes()),
        Ok(vec![
            Command::CreateBindGroup {
                group: handle(5, 6),
                label: Some("material".into()),
                layout: handle(93, 94),
                entries: entries.to_vec(),
                variable_count: Some(2),
            },
            Command::DestroyBindGroup {
                group: handle(7, 8)
            },
        ])
    );

    // The two entries sharing binding 5 differ only in `array_index`, so a body
    // that read it where `binding` goes, or a list keyed on binding, loses one.
    assert_eq!(entries[4].binding, entries[5].binding);
    assert_ne!(entries[4].array_index, entries[5].array_index);
    assert_ne!(entries[4].resource, entries[5].resource);
}

/// **`WHOLE_BUFFER` in a buffer entry's `size` crosses as `u64::MAX` and is not
/// resolved here.**
///
/// It is [`BindingResource::WHOLE_BUFFER`], and the sentinel rule is `lod_max`'s:
/// the encoder never resolves one, because only the replayer has the information
/// to. So this asserts the eight bytes on the wire, not just the decode — a
/// writer that turned the sentinel into WebGPU's absent member would still
/// round-trip through this crate's reader while sending a length no browser can
/// tell from a real one. **It must not cross as `18446744073709551615`**, which
/// is what a `Number` on the far side would round it to; here it is the max
/// integer verbatim, and the replayer resolves it to an absent
/// `GPUBufferBinding.size`.
#[test]
fn whole_buffer_in_a_binding_crosses_as_the_max_integer_rather_than_being_resolved() {
    let entry = BindGroupEntry {
        binding: 0,
        array_index: 0,
        resource: BindingResource::whole_buffer(handle(11, 12)),
    };
    let stream = group_of(&[entry], None);
    let bytes = stream.bytes();

    // The `size` is the last eight bytes of the buffer resource: the code, the
    // handle, and the `offset` come before it.
    let size_at = GROUP_RESOURCE_CODE_AT + 1 + 8 + 8;
    assert_eq!(
        &bytes[size_at..size_at + 8],
        &u64::MAX.to_le_bytes(),
        "the encoder resolved WHOLE_BUFFER instead of carrying it"
    );

    match &decode_stream(bytes).expect("a stream this crate wrote decodes")[0] {
        Command::CreateBindGroup { entries, .. } => {
            let BindingResource::Buffer { size, .. } = entries[0].resource else {
                panic!("expected a buffer resource");
            };
            assert_eq!(size, BindingResource::WHOLE_BUFFER);
        }
        other => panic!("expected CreateBindGroup, got {}", other.name()),
    }
}

/// **A `BindingResource` discriminant no variant claims is refused**, and this
/// table's fold is the most dangerous on the stream: a handle carries no kind, so
/// the discriminant is the only thing saying which resource table an id indexes,
/// and the bodies are different lengths besides.
///
/// **What turns it red.** A catch-all arm in `read_binding_resource`. A table
/// with a row too many, which the code one past the last claimed one lands on and
/// which `0xFF` never would.
#[test]
fn a_binding_resource_code_no_variant_claims_is_refused_rather_than_folded_into_a_neighbour() {
    let whole = group_of(&[buffer_entry()], None).bytes().to_vec();
    assert_eq!(
        whole[GROUP_RESOURCE_CODE_AT],
        tag::BINDING_RESOURCE_BUFFER,
        "the offset this test corrupts has moved"
    );

    for code in [0x7F, tag::BINDING_RESOURCE_CODES] {
        let mut bytes = whole.clone();
        bytes[GROUP_RESOURCE_CODE_AT] = code;
        assert_eq!(
            decode_stream(&bytes),
            Err(DecodeError::InvalidEnum {
                field: "BindGroupEntry::resource",
                code: code.into(),
            }),
            "code {code:#04x}"
        );
    }
}

/// **A timed pass is not an untimed one**, and the two query indices do not
/// swap.
///
/// The trap this guards is the one the whole reshape exists for: a pass whose
/// `timestampWrites` were dropped on the wire replays as a pass that runs and
/// measures nothing, and a profiler then reads two zeros out of a set nobody
/// wrote and reports them as a duration. Both pass commands carry the field, so
/// both are checked here — a copy-paste that encoded it on one and not the other
/// would leave every compute pass untimed with nothing else noticing.
///
/// The indices go over in declaration order, and they are asserted apart:
/// `beginning_of_pass` and `end_of_pass` are two `u32` in a row, so a
/// transposition is invisible to any test that used the same number twice.
#[test]
fn a_timed_pass_is_distinguishable_from_an_untimed_one_on_both_pass_commands() {
    let writes = PassTimestampWrites {
        set: handle(41, 42),
        beginning_of_pass: 6,
        end_of_pass: 19,
    };
    let render = |timestamp_writes| {
        let mut stream = StreamWriter::new();
        stream.begin_render_pass(&crcbl_hal::RenderPassDesc {
            label: None,
            color_attachments: &[],
            depth_stencil_attachment: None,
            render_area: crcbl_hal::Rect2d::from_size(4, 4),
            timestamp_writes,
            statistics_writes: None,
        });
        stream
    };
    let compute = |timestamp_writes| {
        let mut stream = StreamWriter::new();
        stream.begin_compute_pass(&crcbl_hal::ComputePassDesc {
            label: None,
            timestamp_writes,
            statistics_writes: None,
        });
        stream
    };

    for (what, build) in [
        ("BeginRenderPass", &render as &dyn Fn(_) -> StreamWriter),
        ("BeginComputePass", &compute),
    ] {
        let absent = build(None);
        let present = build(Some(writes));
        assert_ne!(absent.bytes(), present.bytes(), "{what}");
        // The set and the two indices, and nothing else: an absent field is the
        // presence byte alone.
        assert_eq!(
            absent.bytes().len() + 8 + 4 + 4,
            present.bytes().len(),
            "{what}"
        );

        let absent = decode_stream(absent.bytes()).expect("a stream this crate wrote decodes");
        let present = decode_stream(present.bytes()).expect("a stream this crate wrote decodes");
        let read = |command: &Command| match command {
            Command::BeginRenderPass {
                timestamp_writes, ..
            }
            | Command::BeginComputePass {
                timestamp_writes, ..
            } => *timestamp_writes,
            other => panic!("{what}: expected a pass, got {other:?}"),
        };
        assert_eq!(read(&absent[0]), None, "{what}");
        assert_eq!(read(&present[0]), Some(writes), "{what}");
        // Not merely `Some`: the two indices arrive the way round they were
        // written, which is what a report of a negative duration would be.
        let Some(back) = read(&present[0]) else {
            unreachable!("just asserted Some")
        };
        assert_eq!(back.beginning_of_pass, 6, "{what}");
        assert_eq!(back.end_of_pass, 19, "{what}");

        // A byte that is neither presence value is refused rather than read as
        // truthy. The presence byte is the last byte of an untimed pass's body.
        let mut wire = build(None).bytes().to_vec();
        let presence_at = wire.len() - 1;
        wire[presence_at] = 2;
        let field = if what == "BeginRenderPass" {
            "RenderPassDesc::timestamp_writes"
        } else {
            "ComputePassDesc::timestamp_writes"
        };
        assert_eq!(
            decode_stream(&wire),
            Err(DecodeError::InvalidEnum { field, code: 2 }),
            "{what}"
        );
    }
}

/// **A present `variable_count` is not an absent one**, the optional-scalar rule
/// for the field WebGPU cannot express.
///
/// `Some(0)` is the trap: a decoder that read the presence byte as the value
/// would turn "no variable count" into "a variable count of zero", which the
/// replayer would then refuse as a runtime-sized array rather than pass on as
/// the fixed-size layout `None` means.
#[test]
fn an_absent_variable_count_is_distinguishable_from_a_present_one() {
    let absent = group_of(&[buffer_entry()], None);
    let zero = group_of(&[buffer_entry()], Some(0));
    assert_ne!(absent.bytes(), zero.bytes());
    // The absent one is four bytes shorter: the count is not written when there
    // is nothing to write.
    assert_eq!(absent.bytes().len() + 4, zero.bytes().len());

    let absent = decode_stream(absent.bytes()).expect("a stream this crate wrote decodes");
    let zero = decode_stream(zero.bytes()).expect("a stream this crate wrote decodes");
    match (&absent[0], &zero[0]) {
        (
            Command::CreateBindGroup {
                variable_count: absent,
                ..
            },
            Command::CreateBindGroup {
                variable_count: zero,
                ..
            },
        ) => {
            assert_eq!(*absent, None);
            assert_eq!(*zero, Some(0));
        }
        _ => panic!("expected two CreateBindGroups"),
    }

    // A byte that is neither presence value is refused rather than read as
    // truthy. The presence byte is the last byte of an absent-count body.
    let mut wire = group_of(&[buffer_entry()], None).bytes().to_vec();
    let presence_at = wire.len() - 1;
    wire[presence_at] = 2;
    assert_eq!(
        decode_stream(&wire),
        Err(DecodeError::InvalidEnum {
            field: "BindGroupDesc::variable_count",
            code: 2,
        })
    );
}

/// **Zero `mip_levels` and zero `samples` cross rather than being refused**, and
/// this is the test that pins the decision.
///
/// Both are meaningless to a device, and neither is a malformed *stream*: the
/// wire form of a `u32` claims every value, so there is nothing here for a
/// decoder to reject that a `from_bits` or an enum table would reject. Refusing
/// would also have to happen in the writer, which the crate's own rule requires
/// — it asserts what the reader enforces — and the writer has only a panic to
/// refuse with, in the middle of a frame's recording, for a call whose contract
/// is to return `Ok(handle)` immediately. So an invalid descriptor stays a
/// creation failure and arrives through `Device::take_error`.
#[test]
fn a_zero_mip_count_or_sample_count_is_carried_rather_than_refused() {
    let mut stream = StreamWriter::new();
    stream.create_image(
        handle(1, 1),
        &ImageDesc {
            label: None,
            image_type: ImageType::D2,
            extent: Extent3d::d2(4, 4),
            format: Format::R8Unorm,
            mip_levels: 0,
            samples: 0,
            usage: ImageUsage::SAMPLED,
        },
    );

    match &decode_stream(stream.bytes()).expect("a stream this crate wrote decodes")[0] {
        Command::CreateImage {
            mip_levels,
            samples,
            ..
        } => assert_eq!((*mip_levels, *samples), (0, 0)),
        other => panic!("expected CreateImage, got {}", other.name()),
    }
}

/// A dimensionality code no variant claims is an error rather than the
/// neighbour one byte away — the rule `tag::image_type_from_code` and
/// `tag::image_view_type_from_code` state, seen through a whole command.
#[test]
fn a_dimensionality_code_no_variant_claims_is_refused_rather_than_folded_into_a_neighbour() {
    // Tag, the handle, the absent label's presence byte — then the image type.
    let mut stream = StreamWriter::new();
    stream.create_image(
        handle(1, 1),
        &ImageDesc {
            label: None,
            image_type: ImageType::D2,
            extent: Extent3d::d2(8, 8),
            format: Format::R8Unorm,
            mip_levels: 1,
            samples: 1,
            usage: ImageUsage::SAMPLED,
        },
    );
    let mut bytes = stream.bytes().to_vec();
    bytes[tag::HEADER_BYTES + 1 + 8 + 1] = 0x7F;
    assert_eq!(
        decode_stream(&bytes),
        Err(DecodeError::InvalidEnum {
            field: "ImageDesc::image_type",
            code: 0x7F,
        })
    );

    // The format is the byte after the extent, and it is the table this slice
    // reuses rather than writes a second copy of.
    let mut bytes = stream.bytes().to_vec();
    bytes[tag::HEADER_BYTES + 1 + 8 + 1 + 1 + 12] = 0x7F;
    assert_eq!(
        decode_stream(&bytes),
        Err(DecodeError::InvalidEnum {
            field: "ImageDesc::format",
            code: 0x7F,
        })
    );

    // A view's own dimensionality sits behind a second handle: tag, the view's
    // id, the absent label, then the image's id.
    let mut stream = StreamWriter::new();
    stream.create_image_view(
        handle(1, 1),
        &ImageViewDesc {
            label: None,
            image: handle(2, 2),
            view_type: ImageViewType::D2,
            format: Format::R8Unorm,
            range: ImageSubresourceRange::all(Format::R8Unorm),
        },
    );
    let mut bytes = stream.bytes().to_vec();
    bytes[tag::HEADER_BYTES + 1 + 8 + 1 + 8] = 0x7F;
    assert_eq!(
        decode_stream(&bytes),
        Err(DecodeError::InvalidEnum {
            field: "ImageViewDesc::view_type",
            code: 0x7F,
        })
    );
}

/// The two new bitflags words go over as `bits()` and come back through
/// `from_bits`, so a bit no flag claims is refused rather than truncated away —
/// which for a usage word would create an image the caller cannot bind, and for
/// an aspect a view onto a plane nobody named.
#[test]
fn an_image_usage_or_aspect_bit_no_flag_claims_is_refused_rather_than_dropped() {
    let mut stream = StreamWriter::new();
    stream.create_image(
        handle(1, 1),
        &ImageDesc {
            label: None,
            image_type: ImageType::D2,
            extent: Extent3d::d2(8, 8),
            format: Format::R8Unorm,
            mip_levels: 1,
            samples: 1,
            usage: ImageUsage::SAMPLED,
        },
    );
    // The usage word is the last four bytes of the body.
    let mut bytes = stream.bytes().to_vec();
    let usage_at = bytes.len() - 4;
    bytes[usage_at..].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(
        decode_stream(&bytes),
        Err(DecodeError::InvalidEnum {
            field: "ImageDesc::usage",
            code: u32::MAX.into(),
        })
    );

    let mut stream = StreamWriter::new();
    stream.create_image_view(
        handle(1, 1),
        &ImageViewDesc {
            label: None,
            image: handle(2, 2),
            view_type: ImageViewType::D2,
            format: Format::R8Unorm,
            range: ImageSubresourceRange::all(Format::R8Unorm),
        },
    );
    // The aspect opens the range, which is the last twenty bytes of the body.
    let mut bytes = stream.bytes().to_vec();
    let aspect_at = bytes.len() - 20;
    bytes[aspect_at..aspect_at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(
        decode_stream(&bytes),
        Err(DecodeError::InvalidEnum {
            field: "ImageSubresourceRange::aspect",
            code: u32::MAX.into(),
        })
    );
}

/// **The capability query is a tag and nothing else**, so the byte after it is
/// the next command's tag.
///
/// The command after it is what makes that checkable: a writer that still put a
/// handle and an adapter id on the wire, or a reader that still consumed twelve
/// bytes, does not merely mis-read one command — it walks into or over its
/// neighbour, and the buffer decodes to the wrong number of commands. A query on
/// its own would decode cleanly either way, because a reader running off the end
/// of a one-command buffer is a `TooShort` that a writer's extra bytes cover up.
///
/// `create_surface` before it, so the pair is also the shape the HAL call is
/// made in: a surface exists, and the query names it nowhere.
#[test]
fn a_surface_capability_query_is_a_tag_with_no_body_after_it() {
    let surface = handle(63, 64);
    let mut stream = StreamWriter::new();
    stream.create_surface(surface, 19);
    stream.surface_caps();
    stream.enumerate_adapters();

    assert_eq!(
        decode_stream(stream.bytes()),
        Ok(vec![
            Command::CreateSurface {
                surface,
                canvas_id: 19,
            },
            Command::SurfaceCaps,
            Command::EnumerateAdapters,
        ])
    );
}

/// The replayer's obligation seen from the decoder's side: the decode consults
/// no table, so a destroy naming an id nothing created is a well-formed command
/// rather than corruption. The replayer turns it into a no-op.
#[test]
fn a_destroy_for_an_id_the_stream_never_created_decodes_cleanly() {
    let mut stream = StreamWriter::new();
    stream.destroy_buffer(handle(9999, 7));
    assert_eq!(
        decode_stream(stream.bytes()),
        Ok(vec![Command::DestroyBuffer {
            buffer: handle(9999, 7)
        }])
    );
}

/// **The two feature words are not interchangeable**, and they are adjacent on
/// the wire, which is how a pair gets swapped. Required and optional are given
/// disjoint values so a swap cannot compare equal — and the required word holds
/// a flag WebGPU cannot satisfy, because dropping those in the encoder is the
/// mistake that would turn a refusal into a device.
#[test]
fn a_device_request_carries_both_feature_words_the_way_round_the_descriptor_had_them() {
    let desc = DeviceDesc {
        label: Some("engine"),
        adapter: AdapterId(2),
        required_features: Features::COMPUTE | Features::TIMELINE_SEMAPHORE,
        optional_features: Features::TIMESTAMP_QUERY,
        compatible_surface: Some(handle(5, 6)),
    };
    let mut stream = StreamWriter::new();
    stream.request_device(&desc);

    let decoded = decode_stream(stream.bytes()).expect("a stream this crate wrote decodes");
    assert_eq!(
        decoded,
        vec![Command::RequestDevice {
            adapter: AdapterId(2),
            label: Some("engine".into()),
            required_features: desc.required_features,
            optional_features: desc.optional_features,
            compatible_surface: desc.compatible_surface,
        }]
    );
    assert!(
        desc.required_features
            .intersection(desc.optional_features)
            .is_empty(),
        "the test would not notice the two words swapped otherwise"
    );
}

/// A feature bit no flag claims is refused on the command side too. Truncating
/// would quietly move a required feature out of the request, which is the one
/// thing `required` cannot survive.
#[test]
fn a_feature_bit_no_flag_claims_in_a_device_request_is_refused_rather_than_dropped() {
    let mut stream = StreamWriter::new();
    stream.request_device(&DeviceDesc {
        label: None,
        adapter: AdapterId(0),
        required_features: Features::COMPUTE,
        optional_features: Features::empty(),
        compatible_surface: None,
    });
    let mut bytes = stream.bytes().to_vec();
    // Tag, the adapter id, the absent label's presence byte, then the word.
    let at = tag::HEADER_BYTES + 1 + 4 + 1;
    let unclaimed = Features::all().bits() | (1 << 32);
    bytes[at..at + 8].copy_from_slice(&unclaimed.to_le_bytes());
    assert_eq!(
        decode_stream(&bytes),
        Err(DecodeError::InvalidEnum {
            field: "DeviceDesc::required_features",
            code: unclaimed,
        })
    );

    // …and the optional word is checked separately, one field further on.
    let mut bytes = stream.bytes().to_vec();
    bytes[at + 8..at + 16].copy_from_slice(&unclaimed.to_le_bytes());
    assert_eq!(
        decode_stream(&bytes),
        Err(DecodeError::InvalidEnum {
            field: "DeviceDesc::optional_features",
            code: unclaimed,
        })
    );
}

#[test]
fn every_command_has_its_own_name() {
    let commands = every_command();
    let mut names: Vec<&str> = commands.iter().map(Command::name).collect();
    names.sort_unstable();
    names.dedup();
    // `every_command` holds three CreateBuffers, three CreateImages, six
    // CreateImageViews, four CreateSamplers, six CreateBindGroupLayouts, two
    // CreateBindGroups, three CreateShaderModules, two CreatePipelineLayouts, one
    // CreateComputePipeline and its DestroyComputePipeline, one
    // CreateGraphicsPipeline and its DestroyGraphicsPipeline, two each of
    // BeginRenderPass, BindGroup, BeginComputePass, RequestDevice, Submit,
    // RequestReadback and Present, and one each of the rest of the readback path
    // (CreateCommandEncoder, EndRenderPass, CopyImageToBuffer, Finish,
    // PollReadback, DestroyReadback, DestroyCommandBuffer) and of the compute pass
    // (BindComputePipeline, Dispatch, DispatchIndirect, EndComputePass,
    // CopyBufferToBuffer), the
    // remaining copies and fill (CopyBufferToImage, CopyImageToImage, ClearBuffer),
    // the host→buffer upload (WriteBuffer), the dynamic viewport and scissor the
    // graph sets on every pass and the stencil reference a masked pass sets
    // (SetViewport, SetScissor, SetStencilReference), the UI pass's indexed
    // draw (BindIndexBuffer, DrawIndexed), the indirect draws the geometry path
    // unrolls (DrawIndirect, DrawIndexedIndirect), the no-op barrier
    // (PipelineBarrier, twice but one name), and the presentation
    // family (CreateSwapchain, AcquireNextFrame, DestroySwapchain and
    // ReconfigureSwapchain) — so the distinct-name count is what the writer has
    // methods for. The debug ops the device advertises through
    // `Features::DEBUG_MARKERS` add two more names beside BeginDebugLabel
    // (EndDebugLabel, InsertDebugMarker). The offscreen surface
    // (CreateOffscreenSurface) is the twin of CreateSurface and adds one name of
    // its own, and the out-of-band error ask (TakeError) adds one more. The query
    // spine adds the last five: three CreateQuerySets, one per QueryKind, and one
    // each of DestroyQuerySet, ResetQuerySet, ResolveQuerySet and QueryResults.
    assert_eq!(names.len(), 72);
    assert!(names.iter().all(|name| !name.is_empty()));
}
