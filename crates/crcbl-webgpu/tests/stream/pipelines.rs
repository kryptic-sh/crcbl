//! Encoding tests for shader modules, pipeline layouts, compute, and graphics pipelines.

use crcbl_hal::{
    BindGroupLayoutHandle, BlendFactor, BlendOp, BlendState, ColorTargetState, ColorWrites,
    CompareOp, ComputePipelineDesc, CullMode, DepthBias, DepthStencilState, Format, FrontFace,
    GraphicsPipelineDesc, MultisampleState, PipelineLayoutDesc, PolygonMode, PrimitiveState,
    PrimitiveTopology, PushConstantRange, ShaderEntry, ShaderModuleDesc, ShaderStages,
    StencilFaceState, StencilOp, StencilState,
};
use crcbl_webgpu::{Command, DecodeError, StreamWriter, decode_stream, tag};

use crate::corpus::handle;

// ── Shader modules ────────────────────────────────────────────────────────────

/// Encodes one unlabelled shader module holding the four artifacts given, and
/// returns its bytes. The label is absent so every field after it sits at a
/// fixed offset.
fn module_of(
    spirv: &[u32],
    wgsl: Option<&str>,
    msl: Option<&str>,
    dxil: &[(&str, &[u8])],
) -> Vec<u8> {
    let mut stream = StreamWriter::new();
    stream.create_shader_module(
        handle(1, 1),
        &ShaderModuleDesc {
            label: None,
            spirv,
            wgsl,
            msl,
            dxil,
        },
    );
    stream.bytes().to_vec()
}

/// The single command a `module_of` buffer decodes to.
fn decode_module(bytes: &[u8]) -> Command {
    decode_stream(bytes)
        .expect("a stream this crate wrote decodes")
        .into_iter()
        .next()
        .expect("one command")
}

/// **Every field of the seam's heaviest descriptor crosses, in the descriptor's
/// order, with all four artifacts non-trivial.**
///
/// The round trip over the corpus says the whole set survives; what this pins is
/// that no artifact can be dropped or read in another's place — every value is
/// distinct, and the `dxil` list's two entries differ in both their string and
/// their container lengths so a decoder reading the wrong length for either leaf
/// answers a different module.
#[test]
fn a_shader_module_carries_every_artifact_in_the_descriptors_order() {
    let module = handle(5, 6);
    let spirv = [0x0723_0203u32, 0x0001_0600, 42, 7, 0];
    let dxil: &[(&str, &[u8])] = &[
        ("vsMain", &[0xDE, 0xAD, 0xBE, 0xEF]),
        ("fragment", &[0x01, 0x02]),
    ];
    let mut stream = StreamWriter::new();
    stream.create_shader_module(
        module,
        &ShaderModuleDesc {
            label: Some("mesh.slang"),
            spirv: &spirv,
            wgsl: Some("@vertex fn vs() {}"),
            msl: Some("vertex void vs() {}"),
            dxil,
        },
    );
    stream.destroy_shader_module(handle(7, 8));

    assert_eq!(
        decode_stream(stream.bytes()),
        Ok(vec![
            Command::CreateShaderModule {
                module,
                label: Some("mesh.slang".into()),
                spirv: spirv.to_vec(),
                wgsl: Some("@vertex fn vs() {}".into()),
                msl: Some("vertex void vs() {}".into()),
                dxil: vec![
                    ("vsMain".into(), vec![0xDE, 0xAD, 0xBE, 0xEF]),
                    ("fragment".into(), vec![0x01, 0x02]),
                ],
            },
            Command::DestroyShaderModule {
                module: handle(7, 8),
            },
        ])
    );
}

/// **The four absence conventions each survive, and they are four distinct
/// traps.** `spirv` empty is absent; `wgsl` and `msl` keep `Some("")` — a valid
/// empty module — apart from `None`; and `dxil`'s empty list is absence while a
/// pair whose container is empty is a present, truncated artifact. A decoder
/// that treated `Some("")` as `None`, or an empty container as an absent
/// artifact, goes red here.
#[test]
fn a_shader_module_keeps_each_artifacts_absence_convention_distinct() {
    match decode_module(&module_of(&[], Some(""), Some(""), &[("main", &[])])) {
        Command::CreateShaderModule {
            spirv,
            wgsl,
            msl,
            dxil,
            ..
        } => {
            assert!(spirv.is_empty(), "an empty spirv slice is absent");
            assert_eq!(
                wgsl.as_deref(),
                Some(""),
                "a Some(\"\") wgsl is present and empty, not None"
            );
            assert_eq!(
                msl.as_deref(),
                Some(""),
                "a Some(\"\") msl is present and empty, not None"
            );
            assert_eq!(
                dxil,
                vec![("main".to_string(), Vec::new())],
                "a pair whose container is empty is a present, truncated artifact"
            );
        }
        other => panic!("expected CreateShaderModule, got {}", other.name()),
    }
    match decode_module(&module_of(&[7], None, None, &[])) {
        Command::CreateShaderModule {
            spirv,
            wgsl,
            msl,
            dxil,
            ..
        } => {
            assert_eq!(spirv, vec![7], "a non-empty spirv slice is present");
            assert_eq!(wgsl, None, "an absent wgsl is None, not Some(\"\")");
            assert_eq!(msl, None, "an absent msl is None, not Some(\"\")");
            assert!(dxil.is_empty(), "the empty dxil list is absence");
        }
        other => panic!("expected CreateShaderModule, got {}", other.name()),
    }

    // …and each convention moves the bytes, which is what says the distinction is
    // on the wire rather than only in this crate's own reader.
    assert_ne!(
        module_of(&[], None, None, &[]),
        module_of(&[7], None, None, &[]),
        "spirv empty and non-empty must differ"
    );
    assert_ne!(
        module_of(&[], None, None, &[]),
        module_of(&[], Some(""), None, &[]),
        "wgsl None and Some(\"\") must differ"
    );
    assert_ne!(
        module_of(&[], Some(""), None, &[]),
        module_of(&[], Some("x"), None, &[]),
        "wgsl Some(\"\") and Some(\"x\") must differ"
    );
    assert_ne!(
        module_of(&[], None, None, &[]),
        module_of(&[], None, Some(""), &[]),
        "msl None and Some(\"\") must differ"
    );
    assert_ne!(
        module_of(&[], None, Some(""), &[]),
        module_of(&[], None, Some("x"), &[]),
        "msl Some(\"\") and Some(\"x\") must differ"
    );
    assert_ne!(
        module_of(&[], None, None, &[]),
        module_of(&[], None, None, &[("main", &[])]),
        "an empty dxil list and a pair with an empty container must differ"
    );
}

/// **The `spirv` words survive bit for bit and the reader returns the right
/// count**, carried as a `u32` word count then that many little-endian words.
///
/// A byte-length or decimal encoding, or a reader that returned a wrong count,
/// would not reproduce the bytes: the assertion is on the wire, not just the
/// decode.
#[test]
fn a_shader_modules_spirv_words_survive_bit_for_bit_and_the_reader_returns_the_right_count() {
    let words = [0x0723_0203u32, 0x0001_0600, 0xDEAD_BEEF, 0, u32::MAX];
    let bytes = module_of(&words, None, None, &[]);
    match decode_module(&bytes) {
        Command::CreateShaderModule { spirv, .. } => {
            assert_eq!(spirv.len(), words.len(), "the reader returns every word");
            assert_eq!(spirv, words.to_vec(), "each word survives bit for bit");
        }
        other => panic!("expected CreateShaderModule, got {}", other.name()),
    }

    // The count and the words are the body after the tag, the handle and the
    // absent label's presence byte.
    let count_at = tag::HEADER_BYTES + 1 + 8 + 1;
    assert_eq!(
        &bytes[count_at..count_at + 4],
        &(words.len() as u32).to_le_bytes(),
        "the word count is a u32 prefix"
    );
    for (index, word) in words.iter().enumerate() {
        let at = count_at + 4 + index * 4;
        assert_eq!(
            &bytes[at..at + 4],
            &word.to_le_bytes(),
            "word {index} is little-endian on the wire"
        );
    }
}

/// **The `dxil` pair-list round-trips, two entries with different string and
/// container lengths.** `dxil` is the worst-shaped field on the seam — a counted
/// list whose element is a length-prefixed string *and* a length-prefixed byte
/// slice — so the two entries below differ in both leaf lengths, and a decoder
/// reading the wrong length for either lands the cursor wrong and answers the
/// wrong pairs.
#[test]
fn a_shader_modules_dxil_pair_list_round_trips_with_two_differently_sized_entries() {
    let dxil: &[(&str, &[u8])] = &[("vsMain", &[1, 2, 3, 4]), ("ps", &[9])];
    assert_ne!(
        dxil[0].0.len(),
        dxil[1].0.len(),
        "the two entry-point names are different lengths"
    );
    assert_ne!(
        dxil[0].1.len(),
        dxil[1].1.len(),
        "the two containers are different lengths"
    );

    match decode_module(&module_of(&[], None, None, dxil)) {
        Command::CreateShaderModule { dxil: got, .. } => {
            assert_eq!(
                got,
                vec![
                    ("vsMain".to_string(), vec![1, 2, 3, 4]),
                    ("ps".to_string(), vec![9]),
                ]
            );
        }
        other => panic!("expected CreateShaderModule, got {}", other.name()),
    }
}

// ── Pipeline layouts ──────────────────────────────────────────────────────────

/// Encodes one unlabelled pipeline layout and returns its bytes. The label is
/// absent so every field after it sits at a fixed offset.
fn pipeline_layout_of(
    bind_group_layouts: &[BindGroupLayoutHandle],
    push_constants: Option<PushConstantRange>,
) -> Vec<u8> {
    let mut stream = StreamWriter::new();
    stream.create_pipeline_layout(
        handle(1, 1),
        &PipelineLayoutDesc {
            label: None,
            bind_group_layouts,
            push_constants,
        },
    );
    stream.bytes().to_vec()
}

/// The single command a `pipeline_layout_of` buffer decodes to.
fn decode_one(bytes: &[u8]) -> Command {
    decode_stream(bytes)
        .expect("a stream this crate wrote decodes")
        .into_iter()
        .next()
        .expect("one command")
}

/// **The bind-group layouts cross in set order and the list is not reversed.**
///
/// `bind_group_layouts` is what a shader's `@group(n)` indexes, so its order is
/// part of the value rather than a presentation of it — a decoder that reversed
/// it would bind the wrong set to the wrong slot. Two distinct handles are what
/// makes a reversal visible: a single-element list decodes identically whichever
/// way a reader walks it.
#[test]
fn a_pipeline_layout_carries_its_bind_group_layout_list_in_set_order() {
    let first = handle(93, 94);
    let second = handle(95, 96);
    let forward = pipeline_layout_of(&[first, second], None);
    let reversed = pipeline_layout_of(&[second, first], None);
    assert_ne!(forward, reversed, "set order is not on the wire");

    match decode_one(&forward) {
        Command::CreatePipelineLayout {
            bind_group_layouts,
            push_constants,
            ..
        } => {
            assert_eq!(bind_group_layouts, vec![first, second]);
            assert_eq!(push_constants, None);
        }
        other => panic!("expected CreatePipelineLayout, got {}", other.name()),
    }
    assert_ne!(
        first.to_bits(),
        second.to_bits(),
        "the test would not notice a reversed list otherwise"
    );
}

/// **A `Some` push-constant range round-trips field for field, and an absent one
/// is a distinct, shorter body.**
///
/// WebGPU has no push constants, so a `Some` is refused by the replayer — but it
/// crosses whole so the replayer can refuse it *by name*, which is the writer's
/// "carry what the caller gives" rule. `offset` and `size` are distinct so a swap
/// cannot pass, and `stages` names two bits so it is more than a single-bit value.
#[test]
fn a_pipeline_layouts_push_constant_range_round_trips_and_an_absent_one_differs() {
    let range = PushConstantRange {
        stages: ShaderStages::VERTEX | ShaderStages::FRAGMENT,
        offset: 16,
        size: 128,
    };
    let present = pipeline_layout_of(&[handle(9, 9)], Some(range));
    let absent = pipeline_layout_of(&[handle(9, 9)], None);
    assert_ne!(present, absent);
    // The absent one is twelve bytes shorter: the stages/offset/size trio is not
    // written when there is nothing to write.
    assert_eq!(absent.len() + 12, present.len());

    match decode_one(&present) {
        Command::CreatePipelineLayout {
            push_constants: Some(got),
            ..
        } => {
            assert_eq!(got.stages, range.stages);
            assert_eq!(got.offset, range.offset);
            assert_eq!(got.size, range.size);
            assert_ne!(
                got.offset, got.size,
                "offset and size are equal, so the test would not notice them swapped"
            );
        }
        other => panic!(
            "expected a present push-constant range, got {}",
            other.name()
        ),
    }
    match decode_one(&absent) {
        Command::CreatePipelineLayout { push_constants, .. } => assert_eq!(push_constants, None),
        other => panic!("expected CreatePipelineLayout, got {}", other.name()),
    }
}

/// **The empty pipeline layout is a layout.** No bind-group layouts and no push
/// constants is the empty pipeline layout, which is legal and must build — the
/// counted list at zero, whose end is the push-constant presence byte rather than
/// the next command.
#[test]
fn an_empty_pipeline_layout_is_a_layout() {
    assert_eq!(
        decode_stream(&pipeline_layout_of(&[], None)),
        Ok(vec![Command::CreatePipelineLayout {
            layout: handle(1, 1),
            label: None,
            bind_group_layouts: Vec::new(),
            push_constants: None,
        }])
    );
}

/// A stage bit no `ShaderStages` flag claims in a push-constant range is refused
/// rather than truncated, and a presence byte that is neither canonical value is
/// refused rather than read as truthy.
#[test]
fn a_push_constant_ranges_stage_bit_and_presence_byte_are_both_checked() {
    let range = PushConstantRange {
        stages: ShaderStages::VERTEX,
        offset: 0,
        size: 4,
    };
    let whole = pipeline_layout_of(&[], Some(range));

    // stages, offset and size are the last twelve bytes of the body; the presence
    // byte is the one before them.
    let stages_at = whole.len() - 12;
    let mut bytes = whole.clone();
    bytes[stages_at..stages_at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(
        decode_stream(&bytes),
        Err(DecodeError::InvalidEnum {
            field: "PushConstantRange::stages",
            code: u32::MAX.into(),
        })
    );

    // One bit past the last claimed stage, where a table that stopped a stage
    // short lands and where `u32::MAX` would not distinguish itself.
    let unclaimed = ShaderStages::all().bits() | (ShaderStages::all().bits() + 1);
    let mut bytes = whole.clone();
    bytes[stages_at..stages_at + 4].copy_from_slice(&unclaimed.to_le_bytes());
    assert!(matches!(
        decode_stream(&bytes),
        Err(DecodeError::InvalidEnum {
            field: "PushConstantRange::stages",
            ..
        })
    ));

    let presence_at = stages_at - 1;
    let mut bytes = whole;
    bytes[presence_at] = 2;
    assert_eq!(
        decode_stream(&bytes),
        Err(DecodeError::InvalidEnum {
            field: "PipelineLayoutDesc::push_constants",
            code: 2,
        })
    );
}

// ── Compute pipelines ─────────────────────────────────────────────────────────

/// **A compute pipeline carries every field of its descriptor in the
/// descriptor's order**, and this is the command where two of those claims are
/// worth the most.
///
/// **The `workgroup_size` is non-uniform on purpose** — `[8, 4, 2]`, three
/// distinct numbers — so a transposition of the three components changes the
/// decode rather than reproducing it. The replayer drops the field (WebGPU reads
/// the real value from the module's `@workgroup_size`), but it round-trips in
/// Rust because Metal reads it from the descriptor, so the wire has to carry it
/// intact.
///
/// **The two handles cross into two *different* tables and are not
/// interchangeable**: `layout` names a pipeline layout and `module` a shader
/// module, and a handle carries no kind, so a body that transposed them would
/// name the wrong object in each. The assertions at the end state that out loud.
#[test]
fn a_compute_pipeline_carries_every_field_of_its_descriptor_in_the_descriptors_order() {
    let pipeline = handle(5, 6);
    let layout = handle(7, 8);
    let module = handle(9, 10);
    let desc = ComputePipelineDesc {
        label: Some("cull"),
        layout,
        compute: ShaderEntry {
            module,
            entry_point: "computeMain",
        },
        workgroup_size: [8, 4, 2],
    };
    let mut stream = StreamWriter::new();
    stream.create_compute_pipeline(pipeline, &desc);
    stream.destroy_compute_pipeline(handle(11, 12));

    assert_eq!(
        decode_stream(stream.bytes()),
        Ok(vec![
            Command::CreateComputePipeline {
                pipeline,
                label: Some("cull".into()),
                layout,
                module,
                entry_point: "computeMain".into(),
                workgroup_size: [8, 4, 2],
            },
            Command::DestroyComputePipeline {
                pipeline: handle(11, 12),
            },
        ])
    );

    let [x, y, z] = desc.workgroup_size;
    assert!(
        x != y && y != z && x != z,
        "two workgroup-size components are equal, so the test would not notice \
         them swapped"
    );
    assert_ne!(
        layout.to_bits(),
        module.to_bits(),
        "the two handles must differ, or the test would not notice them swapped"
    );
}

/// **The non-uniform workgroup size is on the wire, little-endian, all three
/// components**, and an absent label puts them at a fixed offset.
///
/// A writer that dropped a component, or resolved the size to what the module
/// declares, would still round-trip through this crate's reader; the assertion is
/// on the bytes.
#[test]
fn a_compute_pipelines_workgroup_size_is_three_u32s_on_the_wire() {
    let desc = ComputePipelineDesc {
        label: None,
        layout: handle(7, 8),
        compute: ShaderEntry {
            module: handle(9, 10),
            entry_point: "cs",
        },
        workgroup_size: [8, 4, 2],
    };
    let mut stream = StreamWriter::new();
    stream.create_compute_pipeline(handle(1, 1), &desc);
    let bytes = stream.bytes();

    // The three components are the last twelve bytes of the body, behind the
    // pipeline handle, the absent label's presence byte, the two descriptor
    // handles and the two-byte `"cs"` entry point with its length prefix.
    let at = tag::HEADER_BYTES + 1 + 8 + 1 + 8 + 8 + 4 + "cs".len();
    for (index, extent) in desc.workgroup_size.iter().enumerate() {
        let component_at = at + index * 4;
        assert_eq!(
            &bytes[component_at..component_at + 4],
            &extent.to_le_bytes(),
            "workgroup-size component {index} is not little-endian on the wire"
        );
    }
    assert_eq!(bytes.len(), at + 12, "the body has grown a field");
}

/// **An absent label is not a present one for a compute pipeline either**, so
/// the `Some("")`/`None` distinction that decides a WGSL truncation elsewhere is
/// held here too.
#[test]
fn a_compute_pipelines_label_keeps_some_empty_apart_from_none() {
    let base = |label| ComputePipelineDesc {
        label,
        layout: handle(7, 8),
        compute: ShaderEntry {
            module: handle(9, 10),
            entry_point: "main",
        },
        workgroup_size: [1, 1, 1],
    };
    let mut empty = StreamWriter::new();
    empty.create_compute_pipeline(handle(1, 1), &base(Some("")));
    let mut absent = StreamWriter::new();
    absent.create_compute_pipeline(handle(1, 1), &base(None));
    assert_ne!(empty.bytes(), absent.bytes());

    let empty = decode_stream(empty.bytes()).expect("a stream this crate wrote decodes");
    let absent = decode_stream(absent.bytes()).expect("a stream this crate wrote decodes");
    match (&empty[0], &absent[0]) {
        (
            Command::CreateComputePipeline { label: empty, .. },
            Command::CreateComputePipeline { label: absent, .. },
        ) => {
            assert_eq!(empty.as_deref(), Some(""));
            assert_eq!(*absent, None);
        }
        _ => panic!("expected two CreateComputePipelines"),
    }
}

// ── Graphics pipelines ────────────────────────────────────────────────────────

/// A rich, non-default graphics pipeline: a `Some` fragment, a `Some`
/// depth-stencil with a `Some` stencil whose `front` and `back` differ in every
/// field, a non-trivial bias, MSAA 4, and two colour targets with distinct
/// formats — one blended, one not. The one every graphics-pipeline test below
/// varies a field of.
fn rich_graphics_pipeline() -> GraphicsPipelineDesc<'static> {
    GraphicsPipelineDesc {
        label: Some("gbuffer"),
        layout: handle(121, 122),
        vertex: ShaderEntry {
            module: handle(113, 114),
            entry_point: "vertexMain",
        },
        fragment: Some(ShaderEntry {
            module: handle(115, 116),
            entry_point: "fragmentMain",
        }),
        primitive: PrimitiveState {
            topology: PrimitiveTopology::TriangleStrip,
            front_face: FrontFace::Cw,
            cull_mode: CullMode::Back,
            polygon_mode: PolygonMode::Fill,
            depth_clamp: false,
        },
        depth_stencil: Some(DepthStencilState {
            format: Format::D32FloatS8Uint,
            depth_write: false,
            depth_compare: CompareOp::GreaterOrEqual,
            stencil: Some(StencilState {
                front: StencilFaceState {
                    compare: CompareOp::Less,
                    fail_op: StencilOp::Keep,
                    depth_fail_op: StencilOp::IncrementWrap,
                    pass_op: StencilOp::Replace,
                },
                back: StencilFaceState {
                    compare: CompareOp::Greater,
                    fail_op: StencilOp::Zero,
                    depth_fail_op: StencilOp::DecrementClamp,
                    pass_op: StencilOp::Invert,
                },
                read_mask: 0x0F,
                write_mask: 0xF0,
            }),
            bias: DepthBias {
                constant: -2,
                slope_scale: 0.1,
                clamp: 0.25,
            },
        }),
        multisample: MultisampleState {
            samples: 4,
            alpha_to_coverage: true,
        },
        color_targets: &TWO_TARGETS,
    }
}

/// The two colour targets `rich_graphics_pipeline` names, held out so the slice
/// outlives the descriptor a `'static` return needs.
static TWO_TARGETS: [ColorTargetState; 2] = [
    ColorTargetState {
        format: Format::Rgba16Float,
        blend: Some(BlendState {
            color_src: BlendFactor::SrcAlpha,
            color_dst: BlendFactor::OneMinusSrcAlpha,
            color_op: BlendOp::Add,
            alpha_src: BlendFactor::One,
            alpha_dst: BlendFactor::OneMinusSrcAlpha,
            alpha_op: BlendOp::Add,
        }),
        write_mask: ColorWrites::ALL,
    },
    ColorTargetState {
        format: Format::Rg16Float,
        blend: None,
        write_mask: ColorWrites::R.union(ColorWrites::G),
    },
];

/// **The whole nested tree survives a round trip field for field.**
///
/// The claims that cost the most, stated as assertions at the end: the stencil's
/// `front` and `back` differ in every field so a swap goes red, the bias's two
/// floats are bit-exact including one no short decimal names, and the two colour
/// targets stay in order with distinct formats.
#[test]
fn a_graphics_pipeline_carries_its_whole_nested_tree_field_for_field() {
    let desc = rich_graphics_pipeline();
    let mut stream = StreamWriter::new();
    stream.create_graphics_pipeline(handle(131, 132), &desc);
    stream.destroy_graphics_pipeline(handle(133, 134));

    let decoded = decode_stream(stream.bytes()).expect("a stream this crate wrote decodes");
    assert_eq!(decoded.len(), 2);
    let Command::CreateGraphicsPipeline {
        pipeline,
        label,
        layout,
        vertex_module,
        vertex_entry_point,
        fragment,
        primitive,
        depth_stencil,
        multisample,
        color_targets,
    } = &decoded[0]
    else {
        panic!("expected CreateGraphicsPipeline, got {}", decoded[0].name());
    };
    assert_eq!(*pipeline, handle(131, 132));
    assert_eq!(label.as_deref(), Some("gbuffer"));
    assert_eq!(*layout, handle(121, 122));
    assert_eq!(*vertex_module, handle(113, 114));
    assert_eq!(vertex_entry_point, "vertexMain");
    assert_eq!(
        *fragment,
        Some((handle(115, 116), "fragmentMain".to_string()))
    );
    assert_eq!(*primitive, desc.primitive);
    assert_eq!(*depth_stencil, desc.depth_stencil);
    assert_eq!(*multisample, desc.multisample);
    assert_eq!(color_targets.as_slice(), desc.color_targets);
    assert_eq!(
        decoded[1],
        Command::DestroyGraphicsPipeline {
            pipeline: handle(133, 134),
        }
    );

    // The claims worth stating out loud, so the test cannot pass with them
    // quietly untrue.
    let stencil = depth_stencil
        .as_ref()
        .and_then(|ds| ds.stencil.as_ref())
        .expect("the rich pipeline has a stencil");
    assert_ne!(
        stencil.front, stencil.back,
        "front and back are equal, so the test would not notice them swapped"
    );
    assert_ne!(
        stencil.read_mask, stencil.write_mask,
        "the masks are equal, so the test would not notice them swapped"
    );
    let bias = depth_stencil.as_ref().map(|ds| ds.bias).expect("a bias");
    assert_eq!(
        bias.slope_scale, 0.1_f32,
        "the awkward decimal is bit-exact"
    );
    assert_eq!(bias.constant, -2_i32);
    assert_eq!(color_targets.len(), 2);
    assert_ne!(
        color_targets[0].format, color_targets[1].format,
        "the two targets share a format, so a reversal would not be noticed"
    );
    assert!(color_targets[0].blend.is_some() && color_targets[1].blend.is_none());
}

/// **The bias constant crosses as an integer, not as a float that happens to
/// hold one.**
///
/// [`DepthBias::constant`](crcbl_hal::DepthBias::constant) counts the depth
/// buffer's minimum resolvable difference and is an `i32` for the reason
/// `GPUDepthBias` is one, so the word on the wire is signed rather than a float.
/// A round trip over the rich pipeline's `-2` cannot tell the two apart — every
/// small integer survives both — so this uses the smallest positive integer an
/// `f32` cannot represent: a stream that still carried the constant as a float
/// decodes it one short, and the two floats beside it are asserted too so a
/// four-byte shift cannot be what bought the pass.
#[test]
fn the_bias_constant_crosses_as_an_integer_rather_than_as_a_float() {
    // One past the largest integer an `f32`'s 24-bit significand holds.
    const PAST_F32_INTEGERS: i32 = (1 << 24) + 1;
    assert_eq!(
        PAST_F32_INTEGERS as f32 as i32,
        PAST_F32_INTEGERS - 1,
        "the value must be one a float round trip would lose, or this test proves nothing",
    );

    let mut depth_stencil = rich_graphics_pipeline()
        .depth_stencil
        .expect("the rich pipeline has depth-stencil state");
    depth_stencil.bias.constant = PAST_F32_INTEGERS;
    let desc = GraphicsPipelineDesc {
        depth_stencil: Some(depth_stencil),
        ..rich_graphics_pipeline()
    };
    let mut stream = StreamWriter::new();
    stream.create_graphics_pipeline(handle(1, 1), &desc);

    match &decode_stream(stream.bytes()).expect("a stream this crate wrote decodes")[0] {
        Command::CreateGraphicsPipeline { depth_stencil, .. } => {
            let bias = depth_stencil
                .as_ref()
                .expect("the descriptor carried depth-stencil state")
                .bias;
            assert_eq!(bias.constant, PAST_F32_INTEGERS);
            assert_eq!(bias.slope_scale, 0.1_f32);
            assert_eq!(bias.clamp, 0.25_f32);
        }
        other => panic!("expected CreateGraphicsPipeline, got {}", other.name()),
    }
}

/// **An absent fragment is a depth-only pass and a distinct, shorter body** — the
/// `Some("")`/`None` distinction that decides a WGSL truncation elsewhere, applied
/// to the whole fragment stage.
#[test]
fn a_graphics_pipelines_absent_fragment_is_a_shorter_body_than_a_present_one() {
    let present = rich_graphics_pipeline();
    let absent = GraphicsPipelineDesc {
        fragment: None,
        ..rich_graphics_pipeline()
    };
    let mut with = StreamWriter::new();
    with.create_graphics_pipeline(handle(1, 1), &present);
    let mut without = StreamWriter::new();
    without.create_graphics_pipeline(handle(1, 1), &absent);
    assert_ne!(with.bytes(), without.bytes());
    // The absent one is shorter by the fragment module handle and its entry
    // point (its length prefix plus the string), which the present one writes and
    // the absent one does not.
    let fragment_bytes = 8 + 4 + "fragmentMain".len();
    assert_eq!(without.bytes().len() + fragment_bytes, with.bytes().len());

    match decode_stream(without.bytes()).expect("decodes").remove(0) {
        Command::CreateGraphicsPipeline { fragment, .. } => assert_eq!(fragment, None),
        other => panic!("expected CreateGraphicsPipeline, got {}", other.name()),
    }
}

/// **A `None` depth-stencil and an empty colour-target list round-trip** — the
/// two optional/counted fields at their empty extreme, which a reader most easily
/// mistakes for "read until something stops you".
#[test]
fn a_graphics_pipeline_with_no_depth_and_no_targets_round_trips() {
    let desc = GraphicsPipelineDesc {
        depth_stencil: None,
        color_targets: &[],
        ..rich_graphics_pipeline()
    };
    let mut stream = StreamWriter::new();
    stream.create_graphics_pipeline(handle(1, 1), &desc);
    stream.enumerate_adapters();

    let decoded = decode_stream(stream.bytes()).expect("decodes");
    match &decoded[0] {
        Command::CreateGraphicsPipeline {
            depth_stencil,
            color_targets,
            ..
        } => {
            assert_eq!(*depth_stencil, None);
            assert!(color_targets.is_empty());
        }
        other => panic!("expected CreateGraphicsPipeline, got {}", other.name()),
    }
    // The command after it survives: an empty target list ends at the count, not
    // at the next tag.
    assert_eq!(decoded[1], Command::EnumerateAdapters);
}

/// Every nested enum in the tree refuses a code no variant claims, naming the
/// field it belongs to — one red per table — and a `ColorWrites` bit no channel
/// claims is refused rather than truncated.
///
/// The offsets are computed from the wire layout of `rich_graphics_pipeline`
/// behind an absent-then-present body, so each corruption lands on exactly one
/// leaf.
#[test]
fn every_nested_graphics_pipeline_enum_refuses_an_unclaimed_code() {
    let mut stream = StreamWriter::new();
    stream.create_graphics_pipeline(handle(1, 1), &rich_graphics_pipeline());
    let whole = stream.bytes().to_vec();

    // Walk the body to name every leaf's offset. Header, tag, pipeline handle,
    // present label ("gbuffer"), layout handle, vertex module, vertex entry
    // ("vertexMain"), fragment presence + module + entry ("fragmentMain").
    let mut at = tag::HEADER_BYTES + 1; // past the opcode
    at += 8; // pipeline handle
    at += 1 + 4 + "gbuffer".len(); // present label
    at += 8; // layout
    at += 8; // vertex module
    at += 4 + "vertexMain".len(); // vertex entry point
    at += 1; // fragment presence byte (present)
    at += 8; // fragment module
    at += 4 + "fragmentMain".len(); // fragment entry point
    let topology_at = at;
    let front_face_at = topology_at + 1;
    let cull_at = front_face_at + 1;
    let polygon_at = cull_at + 1;
    let depth_clamp_at = polygon_at + 1;
    // depth_stencil: presence, format, depth_write, depth_compare, stencil
    // presence, then front (compare + 3 ops), back (compare + 3 ops).
    let ds_present_at = depth_clamp_at + 1;
    let ds_format_at = ds_present_at + 1;
    let ds_depth_compare_at = ds_format_at + 1 + 1; // + format + depth_write bool
    let stencil_present_at = ds_depth_compare_at + 1;
    let front_compare_at = stencil_present_at + 1;
    let front_fail_at = front_compare_at + 1;
    let back_compare_at = front_compare_at + 4;

    // One leaf per table, each a code no variant claims (0x7F is past every one).
    for (offset, field) in [
        (topology_at, "PrimitiveState::topology"),
        (front_face_at, "PrimitiveState::front_face"),
        (cull_at, "PrimitiveState::cull_mode"),
        (polygon_at, "PrimitiveState::polygon_mode"),
        (ds_format_at, "DepthStencilState::format"),
        (ds_depth_compare_at, "DepthStencilState::depth_compare"),
        (front_compare_at, "StencilFaceState::compare"),
        (front_fail_at, "StencilFaceState::fail_op"),
        (back_compare_at, "StencilFaceState::compare"),
    ] {
        let mut bytes = whole.clone();
        bytes[offset] = 0x7F;
        assert_eq!(
            decode_stream(&bytes),
            Err(DecodeError::InvalidEnum { field, code: 0x7F }),
            "{field} at offset {offset} was not refused",
        );
    }

    // The depth-clamp and stencil presence bytes are presence fields, so a byte
    // that is neither canonical value is refused naming them.
    for (offset, field) in [
        (depth_clamp_at, "PrimitiveState::depth_clamp"),
        (stencil_present_at, "DepthStencilState::stencil"),
    ] {
        let mut bytes = whole.clone();
        bytes[offset] = 2;
        assert_eq!(
            decode_stream(&bytes),
            Err(DecodeError::InvalidEnum { field, code: 2 }),
            "{field} presence byte at offset {offset} was not refused",
        );
    }

    // The colour target's blend factors and ops, and its write mask, are past the
    // multisample block and the target count. Find the first target's format by
    // decoding the untouched stream and locating it relative to the end.
    // multisample is samples(4) + alpha_to_coverage(1) — no sample mask, the
    // seam has none; then the u32 target count; then target 0: format(1), blend
    // presence(1), blend body (6 bytes), write_mask(4); then target 1.
    let stencil_body = 1 + (1 + 3) * 2 + 4 + 4; // present + two faces + two masks
    let bias = 4 + 4 + 4;
    let ms_at = stencil_present_at + stencil_body + bias;
    let target_count_at = ms_at + 4 + 1;
    let target0_format_at = target_count_at + 4;
    let target0_blend_present_at = target0_format_at + 1;
    let target0_color_src_at = target0_blend_present_at + 1;
    let target0_color_op_at = target0_color_src_at + 2;
    let target0_write_mask_at = target0_color_src_at + 6;

    for (offset, field) in [
        (target0_format_at, "ColorTargetState::format"),
        (target0_color_src_at, "BlendState::color_src"),
        (target0_color_op_at, "BlendState::color_op"),
    ] {
        let mut bytes = whole.clone();
        bytes[offset] = 0x7F;
        assert_eq!(
            decode_stream(&bytes),
            Err(DecodeError::InvalidEnum { field, code: 0x7F }),
            "{field} at offset {offset} was not refused",
        );
    }

    // A ColorWrites bit no channel claims — one past ALL — is refused rather than
    // truncated.
    let unclaimed = ColorWrites::all().bits() + 1;
    let mut bytes = whole.clone();
    bytes[target0_write_mask_at..target0_write_mask_at + 4]
        .copy_from_slice(&unclaimed.to_le_bytes());
    assert_eq!(
        decode_stream(&bytes),
        Err(DecodeError::InvalidEnum {
            field: "ColorTargetState::write_mask",
            code: unclaimed.into(),
        })
    );

    // …and the code one past the last claimed topology, where an off-by-one in
    // the table lands and where 0x7F would not.
    let mut bytes = whole;
    bytes[topology_at] = tag::PRIMITIVE_TOPOLOGY_TRIANGLE_STRIP + 1;
    assert!(matches!(
        decode_stream(&bytes),
        Err(DecodeError::InvalidEnum {
            field: "PrimitiveState::topology",
            ..
        })
    ));
}

/// **Neither word the seam dropped is still on the wire.**
///
/// Two `u32`s left `CreateGraphicsPipeline`'s body for the same reason — a
/// backend with no pipeline member to hold them — and each left a place a stray
/// word would fit unnoticed:
///
/// * the stencil reference, which is pass state now (`StencilState` has no field
///   for it and [`Command::SetStencilReference`] is the only channel), so the
///   stencil block ends at `write_mask` and the bias follows immediately;
/// * the sample mask, so the multisample block is the sample count and the
///   coverage flag with the colour-target count straight after.
///
/// A round trip cannot see either: a writer that put a word there and a reader
/// that took one back out would agree with each other and disagree with
/// `web/engine/gpu-stream.js`. So this reads the bytes at both seams and checks
/// what is actually there.
///
/// The offsets are the same walk
/// [`every_nested_graphics_pipeline_enum_refuses_an_unclaimed_code`] does, up to
/// the stencil's two faces and two masks.
#[test]
fn neither_the_stencil_reference_nor_the_sample_mask_still_occupies_a_word() {
    let desc = rich_graphics_pipeline();
    let mut stream = StreamWriter::new();
    stream.create_graphics_pipeline(handle(1, 1), &desc);
    let whole = stream.bytes().to_vec();

    let mut at = tag::HEADER_BYTES + 1; // past the opcode
    at += 8; // pipeline handle
    at += 1 + 4 + "gbuffer".len(); // present label
    at += 8; // layout
    at += 8; // vertex module
    at += 4 + "vertexMain".len(); // vertex entry point
    at += 1 + 8 + 4 + "fragmentMain".len(); // fragment presence, module, entry
    at += 4; // topology, front face, cull mode, polygon mode
    at += 1; // depth_clamp presence byte
    at += 1 + 1 + 1 + 1; // depth-stencil presence, format, depth_write, compare
    at += 1; // stencil presence byte
    at += (1 + 3) * 2; // front and back face states
    at += 4 + 4; // read_mask, write_mask — and nothing after them
    let bias_at = at;

    let constant = i32::from_le_bytes(
        whole[bias_at..bias_at + 4]
            .try_into()
            .expect("four bytes of bias constant"),
    );
    assert_eq!(
        constant,
        desc.depth_stencil
            .expect("the rich pipeline has depth-stencil state")
            .bias
            .constant,
        "the bias must start right after write_mask: a reference word here would push it out",
    );

    // The multisample block follows the bias's three words. It is the sample
    // count and the coverage flag with nothing between them — the seam carries
    // no sample mask, because `MTLRenderPipelineDescriptor` has no member to
    // hold one — and the colour-target count follows immediately. Same argument
    // as the reference word above: writer and reader would agree with each other
    // about a mask word and disagree with `web/engine/gpu-stream.js`, so the
    // bytes are read rather than round-tripped.
    let ms_at = bias_at + 4 * 3;
    let samples = u32::from_le_bytes(
        whole[ms_at..ms_at + 4]
            .try_into()
            .expect("four bytes of sample count"),
    );
    assert_eq!(samples, desc.multisample.samples);
    assert_eq!(
        whole[ms_at + 4],
        tag::PRESENT,
        "alpha_to_coverage must sit right after the sample count: a mask word here would push it \
         out",
    );
    let target_count = u32::from_le_bytes(
        whole[ms_at + 5..ms_at + 9]
            .try_into()
            .expect("four bytes of colour-target count"),
    );
    assert_eq!(
        target_count as usize,
        desc.color_targets.len(),
        "the colour-target count must follow alpha_to_coverage directly",
    );
}
