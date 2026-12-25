//! Copies of shared shader code and generated shader structure.

use super::super::*;
use super::names;

/// The offsets `slangc` actually emitted for `FrameUniforms`, read out of
/// the disassembly. If the shader's field order changes, this is what says
/// so before a driver reads the light direction out of the model matrix.
/// The cascade count is a number in three files and a compiler sees none of
/// the disagreements.
///
/// The sky's rows are written by this crate and read only by arithmetic in
/// `mesh.slang`'s fragment stage, so nothing but this test stands between
/// the two.
///
/// A `mesh.slang` that declared the rows and never added them would leave
/// `set_sky` writing into a lane nothing reads — a caller who asked for a
/// sky and got the frame they had before, with no error anywhere. The
/// widened block would still match `slangc`'s offsets, so the layout test
/// above cannot see it.
#[test]
fn the_fragment_stage_still_adds_the_sky_it_declares() {
    let mesh = include_str!("../../../shaders/mesh.slang");
    let cluster = include_str!("../../../shaders/mesh_cluster.slang");
    // Both files declare the three rows, because they are one buffer and a
    // block short of a row on one side is one whose size the two stages
    // disagree about.
    for row in ["sky_sh_r", "sky_sh_g", "sky_sh_b"] {
        for (name, source) in [("mesh.slang", mesh), ("mesh_cluster.slang", cluster)] {
            assert!(
                source.contains(&format!("float4 {row};")),
                "{name} does not declare `{row}`"
            );
        }
        // And the reader evaluates every one of them. Two channels read
        // from one row is a sky of the wrong colour, which is a picture.
        assert!(
            mesh.contains(&format!("dot(frame.{row}, basis)")),
            "mesh.slang declares `{row}` and never evaluates it"
        );
    }
    // The basis is the normal and a one, which is what makes the packing
    // this crate's `sky::SkyGradient::irradiance` writes — linear band in
    // `xyz`, constant in `w` — the packing the shader unpacks.
    assert!(
        mesh.contains("float3 sky_irradiance(float3 normal)"),
        "mesh.slang no longer has the evaluator the frame rows exist for"
    );
    // And the ambient term sums it. Named against `probe_irradiance`
    // beside it: the two are the same kind of environment and the sum is
    // what makes them add rather than one replacing the other.
    //
    // **Along the bent normal and not the shading one**, which is the
    // bent-normal rung: the direction the
    // occlusion channel carries is the one an environment is sampled along,
    // and a sky evaluated at the shading normal instead is the frame this
    // file drew before the channel was widened.
    assert!(
        mesh.contains("frame.ambient.rgb + sky_irradiance(bent_normal)"),
        "mesh.slang's ambient term no longer adds the sky along the bent normal, so either \
         `set_sky` writes a lane nothing reads or the occlusion channel's direction is not \
         steering anything"
    );
    assert!(
        mesh.contains("probe_irradiance(input.world_position, bent_normal)"),
        "mesh.slang's ambient term no longer samples the irradiance grid along the bent \
         normal"
    );
}

/// **Both geometry stages carry the previous position the block exists
/// for**, and the fragment stage subtracts it.
///
/// `the_uniform_block_matches_the_offsets_slangc_emits` says the member is
/// at the offset the host writes it to; it cannot say that anything reads
/// it. A `mesh.slang` that declared `previous_view_proj` and never
/// multiplied by it would leave the renderer advancing a matrix nothing
/// looks at, and the target would hold a plausible field — the *camera's*
/// motion missing from every pixel — with no error anywhere. That is the
/// same gap `the_fragment_stage_still_adds_the_sky_it_declares` exists for.
///
/// Both files, because the two geometry stages feed one fragment stage: a
/// mesh-shader frame whose previous position came from the current camera
/// would disagree with a raster frame of the same scene, and only a device
/// with a mesh stage would ever see it.
///
/// **And the vertex it carries is the previous frame's, not this one's.**
/// A deformed instance's vertices are rewritten every frame, so the stage
/// that put *this* frame's deformed vertex through the previous transform
/// would draw a swinging limb with the motion of the body it hangs off —
/// a field that is right everywhere a mesh is rigid, which is everywhere
/// this crate's own scenes look. [`GpuInstance::previous_base_vertex`] is
/// where the other run is named and the fetch below is what has to read it.
#[test]
fn both_geometry_stages_emit_the_previous_clip_position() {
    let mesh = include_str!("../../../shaders/mesh.slang");
    let cluster = include_str!("../../../shaders/mesh_cluster.slang");
    for (name, source) in [("mesh.slang", mesh), ("mesh_cluster.slang", cluster)] {
        assert!(
            source.contains("float4x4 previous_view_proj;"),
            "{name} does not declare `previous_view_proj`, so the two blocks are not one \
             buffer"
        );
        assert!(
            source.contains("mul(instance.previous_transform, float4(previous_position, 1.0))"),
            "{name} declares `previous_view_proj` and never carries a vertex through it"
        );
        assert!(
            !source.contains("mul(instance.previous_transform, float4(vertex.position, 1.0))"),
            "{name} puts this frame's vertex through the previous transform, which is the \
             reading a skinned instance's deformation is invisible to"
        );
        assert!(
            source.contains("instance.previous_base_vertex"),
            "{name} never reads the base the previous frame's skinning dispatch wrote, so \
             its previous position cannot be a deformed one"
        );
        assert!(
            source.contains("load_position(index + previous_base"),
            "{name} does not fetch its previous position out of that base"
        );
        assert!(
            source.contains("frame.previous_view_proj,"),
            "{name} transforms the previous position through something other than the \
             previous frame's camera"
        );
    }
    // And the fragment stage subtracts the pair rather than only receiving
    // it. Two interpolants nothing differences are two interpolants.
    assert!(
        mesh.contains("motion_vector(input.clip_position, input.previous_clip_position)"),
        "mesh.slang no longer subtracts the two clip positions, so the motion target holds \
         whatever the last branch happened to leave"
    );
}

/// The stretch of a shader source that decodes a vertex: from the first
/// stream constant to the close of `struct MeshVertex`, with `//` comments
/// dropped and runs of whitespace collapsed.
///
/// Comments are dropped deliberately, on
/// `crcbl_shaders::volumetric::one_function`'s terms: what has to agree
/// between three copies is the arithmetic, and a copy that says in its own
/// words why it exists is a copy doing its job.
fn decode_block(source: &str) -> String {
    let start = source
        .find("static const uint POSITION_WORDS")
        .expect("the shader declares the position stream's width");
    let tail = &source[start..];
    let struct_at = tail
        .find("struct MeshVertex")
        .expect("the shader declares the decoded vertex");
    let end = struct_at
        + tail[struct_at..]
            .find("\n};")
            .expect("the decoded vertex closes")
        + 3;
    tail[..end]
        .lines()
        .map(|line| line.split("//").next().unwrap_or(line))
        .flat_map(str::split_whitespace)
        .collect::<Vec<_>>()
        .join(" ")
}

/// Every shader that touches the vertex pool spells the decode the same
/// way.
///
/// `mesh.slang` pulls the pool, `mesh_cluster.slang` pulls the same pool
/// from a mesh stage, and `skinning.slang` writes it — and there is no
/// shared header, because the compile script hashes one source per artifact
/// and an `#include` would be a file whose edits nothing downstream
/// notices. A drift is not a compile error in any of the three: every file
/// builds, and one pass reads the bytes another wrote as different numbers.
///
/// The two stream widths are checked against this module's strides as well,
/// because a shader stepping by four words where the pool strides five is
/// the same defect arriving from the other side — and no amount of
/// agreement *between* the shaders would see it.
#[test]
fn every_shader_decodes_a_vertex_the_same_way() {
    const MESH: &str = include_str!("../../../shaders/mesh.slang");
    const CLUSTER: &str = include_str!("../../../shaders/mesh_cluster.slang");
    const SKINNING: &str = include_str!("../../../shaders/skinning.slang");

    let declared = decode_block(MESH);
    assert!(
        declared.contains("decode_qtangent") && declared.contains("unpack_unorm16x2"),
        "the block matched in mesh.slang carries no decode, so this comparison \
         checked nothing: {declared}"
    );
    for (name, source) in [
        ("mesh_cluster.slang", CLUSTER),
        ("skinning.slang", SKINNING),
    ] {
        assert_eq!(
            declared,
            decode_block(source),
            "the vertex decode differs between mesh.slang and {name}; one pass would \
             read the vertex pool with arithmetic another wrote it with"
        );
    }

    // The loaders are `mesh.slang`'s and `mesh_cluster.slang`'s alone —
    // `skinning.slang` addresses the pool through its own block rather than
    // a frame one — so they are compared over the two files that have them.
    for line in [
        "uint word = at * POSITION_WORDS;",
        "uint word = frame.vertex_pool.x + at * ATTRIBUTE_WORDS;",
        "vertex.uv0 = range.zw + range.xy * unpack_unorm16x2(vertices[word + 2]);",
    ] {
        for (name, source) in [("mesh.slang", MESH), ("mesh_cluster.slang", CLUSTER)] {
            assert!(
                source.contains(line),
                "{name} does not address the pool with `{line}`"
            );
        }
    }

    for (words, stride) in [
        ("POSITION_WORDS", POSITION_STRIDE),
        ("ATTRIBUTE_WORDS", ATTRIBUTE_STRIDE),
    ] {
        let spelling = format!("static const uint {words} = {};", stride / 4);
        for (name, source) in [
            ("mesh.slang", MESH),
            ("mesh_cluster.slang", CLUSTER),
            ("skinning.slang", SKINNING),
        ] {
            assert!(
                source.contains(&spelling),
                "{name} does not declare `{spelling}`, so it walks the pool at a stride \
                 this module does not write it at"
            );
        }
    }
}

/// The comparison above must be able to see a difference, which a matcher
/// that returned the same thing for every input could not.
#[test]
fn the_decode_comparison_notices_a_changed_line() {
    const MESH: &str = include_str!("../../../shaders/mesh.slang");
    let drifted = MESH.replace("/ 65535.0", "/ 65536.0");
    assert_ne!(
        decode_block(MESH),
        decode_block(&drifted),
        "a changed divisor is invisible to the comparison"
    );
    // And a reworded comment is not a difference, or the guard is one
    // authors route around.
    let recommented = MESH.replace("// low lane first.", "// the low lane first.");
    assert_eq!(decode_block(MESH), decode_block(&recommented));
}

/// One generated entry point's function body: from the line that opens it
/// to the `}` in the first column that closes it.
///
/// Both text targets indent everything inside a function, so a brace at the
/// margin is the close and nothing else is — which is what lets one matcher
/// read WGSL and MSL alike. The name is matched with its opening
/// parenthesis so `vertexMain(` cannot be found inside `depthVertexMain(`,
/// and both artifacts spell an entry point's name verbatim (this crate's
/// `every_shipped_shader_has_wgsl_naming_the_same_entry_points` is what
/// holds them to it).
fn entry_point_body<'a>(artifact: &'a str, name: &str) -> &'a str {
    let opening = format!("{name}(");
    let at = artifact
        .find(&opening)
        .unwrap_or_else(|| panic!("the artifact declares `{name}`"));
    let end = at
        + artifact[at..]
            .find("\n}\n")
            .unwrap_or_else(|| panic!("`{name}` closes at the margin"));
    &artifact[at..end]
}

/// **`depthVertexMain` fetches the position stream and nothing else**,
/// which is the whole of what topic 43 §2's split
/// vertex pool was for.
///
/// The claim is about the code a driver compiles, so it is asked of the
/// committed artifacts rather than of the Slang source: `load_vertex` is
/// the only reader of the attribute region — `every_shader_decodes_a_vertex_the_same_way`
/// above pins the arithmetic that makes it so — and `previous_transform` is
/// the motion vector's, which costs the second `load_position` a depth pass
/// has no use for. `vertexMain` is read beside it in the same artifact so
/// the matcher is shown to be able to find both, which a body that stopped
/// at the wrong brace could not.
///
/// SPIR-V and DXIL are not read here because neither is text and both are
/// compiled from this same source by the same script; what a target-specific
/// codegen could get wrong is the *name*, and that is
/// [`crate`]'s cross-target entry-point tests.
#[test]
fn the_depth_entry_point_fetches_the_position_stream_alone() {
    let shader = &crate::MESH;
    assert!(
        shader
            .entry_points()
            .iter()
            .any(|entry| entry.name() == "depthVertexMain"
                && entry.stage() == crate::Stage::Vertex),
        "the committed manifest exposes no `depthVertexMain` vertex stage, so \
         `crcbl_render::forward`'s depth pipeline has nothing to name"
    );
    let artifacts = [
        ("wgsl/mesh.wgsl", shader.wgsl().expect("mesh commits WGSL")),
        ("msl/mesh.metal", shader.msl().expect("mesh commits MSL")),
    ];
    for (name, artifact) in artifacts {
        let depth = entry_point_body(artifact, "depthVertexMain");
        let color = entry_point_body(artifact, "vertexMain");
        // **Both spellings, because inlining moves the evidence.** A body
        // that decodes a whole vertex either calls `load_vertex` or carries
        // that function's own address arithmetic, and `vertex_pool` — the
        // word where the attribute region begins — is the whole of that
        // arithmetic. Checking only the call would pass an inlined one.
        assert!(
            !depth.contains("load_vertex") && !depth.contains("vertex_pool"),
            "{name}: `depthVertexMain` reaches into the attribute region, which is the \
             {ATTRIBUTE_STRIDE} bytes a vertex it exists to skip"
        );
        assert!(
            !depth.contains("previous_transform"),
            "{name}: `depthVertexMain` builds a motion vector, which costs a second \
             position fetch for a varying no fragment stage reads"
        );
        // And it does fetch a position, so an empty body — or one the
        // matcher cut at the wrong brace — is not read as a pass.
        assert!(
            depth.contains("load_position") || depth.contains("vertices"),
            "{name}: `depthVertexMain` reads no geometry at all, so this checked nothing"
        );
        assert!(
            (color.contains("load_vertex") || color.contains("vertex_pool"))
                && color.contains("previous_transform"),
            "{name}: `vertexMain` reads neither the attribute region nor the previous \
             transform, so the comparison above cannot tell the two entry points apart"
        );
    }
}

/// The lines of an entry point's body that name `argument` somewhere other
/// than the signature it opens with and the one `KernelContext` prologue
/// line that stores it.
///
/// Slang's Metal emission gives every entry point every module global as a
/// parameter and opens the body by copying each into a `KernelContext`
/// struct, whether the body goes on to read it or not — so a store is the
/// signature's own consequence, and anything *else* is a read.
fn reads_of<'a>(body: &'a str, argument: &str) -> Vec<&'a str> {
    let store = format!("= {argument};");
    body.lines()
        .skip(1)
        .filter(|line| names(line, argument))
        .filter(|line| {
            let line = line.trim();
            !(line.starts_with("(&kernelContext") && line.ends_with(&store))
        })
        .collect()
}

/// **`fragmentMain` stores the five geometry globals and reads none of
/// them**, which is what makes `crcbl_render::forward`'s decision to name
/// `ShaderStages::FRAGMENT` on mesh bindings 1 to 5 a permission rather
/// than a cost.
///
/// Slang materialises every module global into every entry point, so
/// `msl/mesh.metal`'s fragment stage takes `vertices`, `instances`, `draw`,
/// `meshes` and `visible_instances` as parameters and copies each into its
/// `KernelContext` — and Metal's debug layer answers a declared argument
/// with nothing bound at it with `missing Buffer binding at index N`, once
/// per draw. The layout therefore declares those rows fragment-visible and
/// `crcbl-mtl` binds them only where the pipeline's own
/// `MTLBinding::isUsed` says the compiled function kept them.
///
/// **If this test ever goes red, that arrangement has to be revisited
/// rather than the test adjusted.** A `mesh.slang` whose fragment stage
/// genuinely reads one of these five would mean `isUsed` reports it true,
/// the bind is issued, and the buffer must actually be *bound* on the
/// fragment stage on every backend — which the layout already permits, but
/// which nothing else in the engine checks. The WebGPU storage-buffer
/// ceiling is the sharp edge: `forward.rs`'s own note records that this
/// layout is at the guaranteed limit in both raster stages already.
///
/// Asked of the committed artifact rather than of the Slang source, for
/// `the_depth_entry_point_fetches_the_position_stream_alone`'s reason: the
/// claim is about the code a driver compiles.
#[test]
fn the_mesh_fragment_stage_stores_the_geometry_globals_without_reading_them() {
    const GEOMETRY: [&str; 5] = [
        "vertices_3",
        "instances_3",
        "draw_3",
        "meshes_3",
        "visible_instances_3",
    ];
    let msl = crate::MESH.msl().expect("mesh commits MSL");
    let body = entry_point_body(msl, "fragmentMain");

    for argument in GEOMETRY {
        assert!(
            names(body.lines().next().expect("a signature"), argument),
            "msl/mesh.metal's fragmentMain no longer declares `{argument}`, so this test is \
             checking nothing — the Slang-generated suffix has moved and the names above \
             have to be re-read off the artifact"
        );
        let reads = reads_of(body, argument);
        assert!(
            reads.is_empty(),
            "msl/mesh.metal's fragmentMain reads `{argument}`:{}\n\
             crcbl_render::forward's mesh layout and crcbl-mtl's reflection mask both treat \
             mesh bindings 1 to 5 as declared-but-unread by the fragment stage; a real read \
             means the buffer has to be bound on the fragment stage of every backend, and \
             that layout is at the WebGPU storage-buffer ceiling in both raster stages",
            reads
                .iter()
                .map(|line| format!("\n  {}", line.trim()))
                .collect::<String>()
        );
    }

    // The matcher has to be able to see a real read, or it is a green light
    // wired to nothing. A dereference of `draw` spliced into a copy of the
    // body is the shape `materials` already has a few lines below the
    // prologue, and it must be named.
    let sabotaged = format!("{body}\n    uint _S999 = draw_3->base_0;");
    let caught = reads_of(&sabotaged, "draw_3");
    assert_eq!(
        caught.len(),
        1,
        "a spliced-in read of `draw_3` was not reported, so the check above cannot fail"
    );
}

/// Every `name [[table(index)]]` an entry point's signature declares, as
/// `(name, table, index)`.
///
/// Parameters are split on `", "`, which cuts a `texture2d<float,
/// access::sample>` in half — harmlessly, because the half that carries the
/// `[[…]]` is the half that carries the parameter's name, and the other has
/// no attribute to be found in it.
fn declared_arguments(signature: &str) -> Vec<(&str, &str, u32)> {
    signature
        .split(", ")
        .filter_map(|parameter| {
            let at = parameter.find(" [[")?;
            let name = parameter[..at].split_whitespace().next_back()?;
            let attribute = &parameter[at + " [[".len()..];
            let attribute = &attribute[..attribute.find("]]")?];
            let (table, index) = attribute.split_once('(')?;
            let index = index.strip_suffix(')')?.parse().ok()?;
            Some((name, table, index))
        })
        .collect()
}

/// **The argument tables `msl/mesh.metal`'s `fragmentMain` declares**, which
/// are the ones `crcbl-mtl` flattens the forward mesh layout onto.
///
/// Metal has no set/binding pair: a shader argument names an index in one of
/// three flat per-stage tables, and `crcbl_mtl::binding` derives that index
/// by counting the same-table entries of the bind group layout that come
/// before it. Nothing at run time compares the two — a layout that placed
/// `materials` at `buffer(5)` would bind the instance runs where the shader
/// reads its material table and draw a wrong picture with a clean log. So
/// the artifact's half of that agreement is pinned here, on every host, and
/// `crcbl-mtl`'s `the_forward_mesh_layout_flattens_onto_the_artifacts_argument_tables`
/// pins the counting rule against the same numbers.
///
/// The names are matched by prefix because Slang appends a disambiguating
/// suffix (`frame_5`, `draw_3`) that a regeneration may renumber; what may
/// not move is which resource sits at which index.
#[test]
fn the_mesh_fragment_stage_declares_the_tables_the_layout_flattens_to() {
    const BUFFERS: [&str; 10] = [
        "frame",
        "vertices",
        "instances",
        "draw",
        "meshes",
        "visible_instances",
        "materials",
        "lights",
        "cluster_lights",
        "probes",
    ];
    const TEXTURES: [&str; 10] = [
        "base_color_textures",
        "shadow_atlas",
        "ambient_occlusion",
        "specular_dfg",
        "normal_textures",
        "ltc_matrix",
        "contact_shadow",
        "probe_visibility",
        "mro_textures",
        "emissive_textures",
    ];
    const SAMPLERS: [&str; 2] = ["base_color_sampler", "shadow_sampler"];

    let msl = crate::MESH.msl().expect("mesh commits MSL");
    let signature = entry_point_body(msl, "fragmentMain")
        .lines()
        .next()
        .expect("a signature");
    let declared = declared_arguments(signature);

    for (table, expected) in [
        ("buffer", BUFFERS.as_slice()),
        ("texture", TEXTURES.as_slice()),
        ("sampler", SAMPLERS.as_slice()),
    ] {
        let mut found: Vec<(&str, u32)> = declared
            .iter()
            .filter(|(_, kind, _)| *kind == table)
            .map(|(name, _, index)| (*name, *index))
            .collect();
        found.sort_by_key(|(_, index)| *index);
        assert_eq!(
            found.len(),
            expected.len(),
            "fragmentMain declares {} {table} arguments and the forward mesh layout flattens \
             to {}: {found:?}",
            found.len(),
            expected.len()
        );
        for (position, (name, index)) in found.iter().enumerate() {
            let wanted = expected[position];
            assert_eq!(
                usize::try_from(*index).expect("an argument index"),
                position,
                "the {table} table has a hole at {position}, and the layout counts entries \
                 rather than reading indices"
            );
            assert!(
                name.starts_with(&format!("{wanted}_")),
                "{table}({index}) is `{name}` and the layout puts `{wanted}` there"
            );
        }
    }

    // And the parser has to be able to see a moved index, or the pin above
    // holds nothing: the same shape as `the_decode_comparison_notices_a_changed_line`.
    let moved = signature.replace("[[buffer(9)]]", "[[buffer(11)]]");
    assert_ne!(
        declared_arguments(signature),
        declared_arguments(&moved),
        "a renumbered argument is invisible to the parser"
    );
}

/// `normal_basis`, character for character, as every shader that transforms
/// a normal must declare it.
///
/// The signature and body only — the doc comment above each copy is
/// deliberately not compared, on
/// `crcbl_shaders::cluster_select`'s terms for `projected_error`: each file
/// says why *it* has the copy, and holding two explanations to one wording
/// buys nothing.
const NORMAL_BASIS: &str = concat!(
    "float3x3 normal_basis(float3x3 basis)\n",
    "{\n",
    "    return float3x3(cross(basis[1], basis[2]),\n",
    "                    cross(basis[2], basis[0]),\n",
    "                    cross(basis[0], basis[1]));\n",
    "}\n",
);

/// `normal_basis` in Rust, transcribed from [`NORMAL_BASIS`] above.
///
/// Slang's `basis[i]` is a **row** and [`glam::Mat3`] is column-major, so
/// the rows come out through one transpose and the cofactor rows go back in
/// through another. That convention is not recalled: it was read off the
/// WGSL `slangc` emits for `m[0]`, which is the column of a `mat3x3<f32>`
/// holding what Slang wrote as a row.
fn normal_basis(basis: glam::Mat3) -> glam::Mat3 {
    let rows = basis.transpose();
    glam::Mat3::from_cols(
        rows.y_axis.cross(rows.z_axis),
        rows.z_axis.cross(rows.x_axis),
        rows.x_axis.cross(rows.y_axis),
    )
    .transpose()
}

/// **Every shader that transforms a normal builds the transform with one
/// function.**
///
/// `mesh.slang`'s vertex stage and `mesh_cluster.slang`'s mesh stage draw
/// the same instances of the same meshes; a normal that differed between
/// them would be one scene lit two ways, and which way depended on whether
/// the device reported a mesh stage. `skinning.slang` is the third copy:
/// it takes a normal through the *blended palette's* linear part rather
/// than through an instance transform, but a normal is a perpendicular
/// whatever produced the matrix, so a skinned mesh shaded off a bare 3×3
/// would be lit unlike the static mesh standing beside it. Equal text
/// cannot differ under any input, which is the stronger of the two
/// assertions available here.
///
/// The second half is what stops a shader declaring the function and never
/// calling it: a copy of `normal_basis` sitting beside a
/// `mul((float3x3)instance.transform, vertex.normal…)` would pass a
/// declaration check and light exactly as wrongly as before. Each source
/// names the matrix it must build one from, because the three do not agree
/// about where their linear part comes from.
#[test]
fn every_shader_that_transforms_a_normal_builds_it_with_one_function() {
    for (name, source, call) in [
        (
            "mesh.slang",
            include_str!("../../../shaders/mesh.slang"),
            "normal_basis((float3x3)instance.transform)",
        ),
        (
            "mesh_cluster.slang",
            include_str!("../../../shaders/mesh_cluster.slang"),
            "normal_basis((float3x3)instance.transform)",
        ),
        (
            "skinning.slang",
            include_str!("../../../shaders/skinning.slang"),
            "normal_basis((float3x3)blended)",
        ),
    ] {
        assert!(
            source.contains(NORMAL_BASIS),
            "{name} does not carry this exact function, so the geometry paths can light \
             one scaled instance two ways:\n{NORMAL_BASIS}"
        );
        assert!(
            source.contains(call),
            "{name} declares `normal_basis` and never builds one from `{call}`, so the \
             declaration is decoration"
        );
        assert!(
            !source.contains("mul((float3x3)instance.transform, vertex.normal"),
            "{name} still takes a normal through the bare 3x3, which is the transform a \
             tangent takes and not the one a normal takes"
        );
    }
}

/// The `frame` word `VertexOutput` carries, as both raster paths must spell
/// it.
///
/// Held byte for byte for [`NORMAL_BASIS`]' reason and one more of its own:
/// this word decides which tangent frame a normal map is sampled in *and*
/// which way its bitangent points, and a copy that built the handedness bit
/// the other way round would light a mesh-shader frame's normal maps as the
/// mirror of the raster frame's — two pictures of one scene, differing by
/// whether the device reported a mesh stage.
const FRAME_WORD: &str = concat!(
    "uint frame_word(uint mesh_flags, TangentFrame basis)\n",
    "{\n",
    "    uint word = (mesh_flags & MESH_AUTHORED_TANGENTS) != 0u ? FRAME_AUTHORED_TANGENTS : 0u;\n",
);

/// **Both raster paths build the tangent-frame varying with one function,
/// and both feed it the mesh row's own flags.**
///
/// `mesh.slang`'s vertex stage and `mesh_cluster.slang`'s mesh stage
/// complete the *same* fragment stage, so the word one of them writes is
/// read by code written against the other. Equal text cannot differ under
/// any input.
///
/// The second assertion is what stops the function being decoration: a copy
/// declared and never called leaves `frame` at whatever the struct was
/// initialised with, and a zero word says "no authored tangents" — which is
/// a mesh-shader frame silently taking the derivative fallback on every mesh
/// that shipped a `TANGENT`, and is a difference no golden of an untangented
/// scene could ever show.
///
/// The third is what stops the tangent going through the wrong matrix. A
/// tangent lies in the surface and takes the transform itself; the cofactor
/// matrix is the one a perpendicular needs, and sending both through it
/// shows up as a normal map lit from the wrong side on every non-uniformly
/// scaled instance — see `skinning.slang`, which argues the pair at length.
#[test]
fn every_shader_builds_the_frame_word_the_same_way() {
    for (name, source, tangent) in [
        (
            "mesh.slang",
            include_str!("../../../shaders/mesh.slang"),
            "precise float3 world_tangent = mul((float3x3)instance.transform, vertex.basis.tangent);",
        ),
        (
            "mesh_cluster.slang",
            include_str!("../../../shaders/mesh_cluster.slang"),
            "precise float3 world_tangent = mul((float3x3)instance.transform, vertex.basis.tangent);",
        ),
    ] {
        assert!(
            source.contains(FRAME_WORD),
            "{name} does not carry this exact function, so the two raster paths can \
             disagree about which frame a normal map is sampled in:\n{FRAME_WORD}"
        );
        assert!(
            source.contains("output.frame = frame_word(mesh.flags, vertex.basis);"),
            "{name} declares `frame_word` and never fills `VertexOutput::frame` from the \
             mesh row with it, so the declaration is decoration and every primitive it \
             emits claims to have no authored tangents"
        );
        assert!(
            source.contains(tangent),
            "{name} does not carry the tangent through the bare 3x3, which is the \
             transform a tangent takes and not the one `normal_basis` builds"
        );
        assert!(
            source.contains(&format!(
                "static const uint MESH_AUTHORED_TANGENTS = {};",
                GpuMesh::MESH_AUTHORED_TANGENTS
            )),
            "{name}'s MESH_AUTHORED_TANGENTS is not the host's {}",
            GpuMesh::MESH_AUTHORED_TANGENTS
        );
    }
}

/// The alpha-mask comparison, as every stage that draws a masked surface
/// must spell it.
///
/// Held byte for byte for [`NORMAL_BASIS`]' reason: what this decides is
/// whether a fragment exists, and a copy that compared the other way round
/// in one stage is a leaf shaded through a hole it still casts a shadow
/// through — a defect no golden of an unmasked scene can show.
const ALPHA_MASKED: &str = concat!(
    "bool alpha_masked(GpuMaterial material, float alpha)\n",
    "{\n",
    "    return (material.flags & ALPHA_MODE_MASK) != 0u && alpha < material.alpha_cutoff;\n",
    "}\n",
);

/// **Every stage that draws a surface cuts its alpha mask, and all of them
/// cut it with one function.**
///
/// Three stages of `mesh.slang` draw a material's own geometry: the shaded
/// one, the depth-only masked one the prepass and the shadow atlas run, and
/// the reflective shadow map's. Each writes something a later pass believes
/// — a colour, a depth, a patch of albedo — so a mask honoured in one and
/// not another is not a softer version of the feature but a different
/// silhouette in each buffer.
///
/// The second assertion is what stops the function being decoration. A copy
/// declared and never called leaves every fragment drawn, which is exactly
/// the picture the tree had before this rung and which every existing
/// golden still matches.
///
/// **The stage a call sits in is what is checked, not the file.** The
/// source is cut at its `[shader("` markers, so a call that drifted out of
/// `depthMaskedFragmentMain` and into the shaded stage — where it would look
/// like it was working — fails here.
#[test]
fn every_stage_cuts_the_alpha_mask_the_same_way() {
    let source = include_str!("../../../shaders/mesh.slang");
    assert!(
        source.contains(ALPHA_MASKED),
        "mesh.slang does not carry this exact function, so its stages can cut one \
         silhouette three ways:\n{ALPHA_MASKED}"
    );
    assert!(
        source.contains(&format!(
            "static const uint ALPHA_MODE_MASK = {};",
            GpuMaterial::ALPHA_MODE_MASK
        )),
        "mesh.slang's ALPHA_MODE_MASK is not the host's {}, so a row the importer marked \
         is a row the shader does not",
        GpuMaterial::ALPHA_MODE_MASK
    );

    // Each `[shader("` opens a stage and the next one ends it, so a chunk is
    // one entry point's attribute, signature and body — which is the unit
    // the claim below is about.
    for entry in [
        "FragmentOutput fragmentMain(",
        "void depthMaskedFragmentMain(",
        "RsmOutput rsmFragmentMain(",
    ] {
        let stage = source
            .split("[shader(\"")
            .find(|chunk| chunk.contains(entry))
            .unwrap_or_else(|| panic!("mesh.slang declares no stage `{entry}`"));
        assert!(
            stage.contains("alpha_masked(material,"),
            "`{entry}` draws a material's surface and never asks whether the fragment was \
             masked away, so a cutout it writes is a full silhouette"
        );
        assert!(
            stage.contains("discard;"),
            "`{entry}` calls `alpha_masked` and discards nothing, so the answer is computed \
             and thrown away"
        );
    }
}

/// glTF's back-face reversal, as both shaded stages must spell it.
///
/// Held byte for byte for [`ALPHA_MASKED`]' reason: what this decides is
/// which way a surface faces, and a copy that reversed on the *front* face
/// in one stage is a scene lit from the wrong side in that pass alone —
/// which no golden of a single-sided scene can show, because the whole
/// function is the identity there.
const DOUBLE_SIDED_NORMAL: &str = concat!(
    "float3 double_sided_normal(GpuMaterial material, float3 normal, bool front_facing)\n",
    "{\n",
    "    return ((material.flags & DOUBLE_SIDED) != 0u && !front_facing) ? -normal : normal;\n",
    "}\n",
);

/// **Both stages that shade a surface reverse a double-sided back face, and
/// both of them do it with one function.**
///
/// [`every_stage_cuts_the_alpha_mask_the_same_way`]'s claim for the other
/// half of glTF 2.0 §3.9.6. Two of `mesh.slang`'s three surface stages
/// evaluate a lighting equation — the shaded one and the reflective shadow
/// map's, which records the normal a probe gathers a patch through — and a
/// back face reversed in one and not the other is a leaf that shades lit and
/// bounces black.
///
/// `depthMaskedFragmentMain` is deliberately **not** in the list: it writes
/// depth and cuts an alpha and evaluates no lighting equation, so it has no
/// normal to reverse. The assertion below is what says so rather than
/// leaving it an omission — a reversal that drifted in there would be
/// reading a side the depth pass has no use for.
///
/// The three claims per stage rule out the three ways this passes wrongly: a
/// stage that never asks the rasteriser which side it is on, one that asks
/// and computes the reversal into a value it drops, and one that reversed by
/// hand rather than through the shared function.
///
/// [`every_stage_cuts_the_alpha_mask_the_same_way`]: fn@every_stage_cuts_the_alpha_mask_the_same_way
#[test]
fn both_shaded_stages_reverse_a_double_sided_back_face() {
    let source = include_str!("../../../shaders/mesh.slang");
    assert!(
        source.contains(DOUBLE_SIDED_NORMAL),
        "mesh.slang does not carry this exact function, so its shaded stages can turn a \
         surface over two ways:\n{DOUBLE_SIDED_NORMAL}"
    );
    assert!(
        source.contains(&format!(
            "static const uint DOUBLE_SIDED = {};",
            GpuMaterial::DOUBLE_SIDED
        )),
        "mesh.slang's DOUBLE_SIDED is not the host's {}, so a row the importer marked is a \
         row the shader does not",
        GpuMaterial::DOUBLE_SIDED
    );

    let stage_of = |entry: &str| -> &str {
        source
            .split("[shader(\"")
            .find(|chunk| chunk.contains(entry))
            .unwrap_or_else(|| panic!("mesh.slang declares no stage `{entry}`"))
    };

    for entry in ["FragmentOutput fragmentMain(", "RsmOutput rsmFragmentMain("] {
        let stage = stage_of(entry);
        assert!(
            stage.contains("SV_IsFrontFace"),
            "`{entry}` shades a surface and never asks the rasteriser which side of it is \
             in front, so a double-sided back face is lit through the front face's normal"
        );
        assert!(
            stage.contains("double_sided_normal(material,"),
            "`{entry}` takes the side and never turns the normal over with it, so the \
             answer is read and thrown away"
        );
        assert!(
            !stage.contains("-vertex_normal"),
            "`{entry}` negates the surface normal by hand somewhere, which is the one way \
             two stages can disagree about a side while both look reversed"
        );
    }

    let depth = stage_of("void depthMaskedFragmentMain(");
    assert!(
        !depth.contains("double_sided_normal("),
        "the depth-only cutout stage evaluates no lighting equation, so it has no normal \
         to reverse and reading a side there is work with no consumer"
    );
}

/// Tokuyoshi and Kaplanyan's kernel, as `mesh.slang` must spell it.
///
/// Held byte for byte for [`ALPHA_MASKED`]' reason and one of its own: this
/// is a transcription from a paper, and the recurring way a transcription
/// goes wrong is a factor that reads plausibly and is not what was
/// published — the filter width unsquared, the factor of two dropped, the
/// clamp applied to the variance instead of to the kernel. Nothing else in
/// this tree knows what the right answer was, so the spelling is the check.
const SPECULAR_AA_KERNEL: &str = concat!(
    "float specular_aa_kernel(float3 normal)\n",
    "{\n",
    "    float3 dndx = ddx(normal);\n",
    "    float3 dndy = ddy(normal);\n",
    "    float variance =\n",
    "        SPECULAR_AA_SIGMA_PX * SPECULAR_AA_SIGMA_PX * (dot(dndx, dndx) + dot(dndy, dndy));\n",
    "    return min(2.0 * variance, SPECULAR_AA_KAPPA);\n",
    "}\n",
);

/// How the shaded stage must widen the lobe with it.
///
/// **The space is the whole claim.** The paper's variance is added to the
/// squared GGX alpha, and adding it to `alpha` instead is the same number
/// in a space where it means something else — a quarter of the widening at
/// this fixture's roughness, which still removes *some* aliasing and so
/// draws a picture a reviewer would accept. `crates/crcbl/tests/render_e2e.rs`
/// measures the difference on a real frame; this holds the source that
/// frame is drawn from.
///
/// The `saturate` is here for the same reason: `alpha2` is at most one and
/// the clamp is the identity on a fragment whose kernel is zero, so the
/// widening cannot cost an unregularised surface its bits.
const SPECULAR_AA_APPLIED: &str = "    alpha2 = saturate(alpha2 + specular_aa_kernel(normal));\n";

/// **The shaded stage widens its lobe by the paper's kernel, and it is the
/// only stage that does.**
///
/// Topic 44's rung 4. The other two stages of this file
/// that draw a material's own geometry write depth and an albedo patch; a
/// specular lobe reaches neither, so a kernel that appeared in one of them
/// would be arithmetic with nowhere to go.
///
/// The second assertion is what stops the function being decoration, on
/// [`every_stage_cuts_the_alpha_mask_the_same_way`]'s terms: a kernel
/// declared and never added leaves every fragment shaded exactly as it was,
/// which is the picture the tree had before this rung and which every
/// golden of a flat-normalled scene still matches.
///
/// [`every_stage_cuts_the_alpha_mask_the_same_way`]: fn@every_stage_cuts_the_alpha_mask_the_same_way
#[test]
fn the_specular_antialiasing_kernel_is_spelled_the_same_way() {
    let source = include_str!("../../../shaders/mesh.slang");
    for (name, spelling) in [
        (
            "SPECULAR_AA_SIGMA_PX",
            format!("static const float SPECULAR_AA_SIGMA_PX = {SPECULAR_AA_SIGMA_PX:.1};"),
        ),
        (
            "SPECULAR_AA_KAPPA",
            format!("static const float SPECULAR_AA_KAPPA = {SPECULAR_AA_KAPPA:.2};"),
        ),
    ] {
        assert!(
            source.contains(&spelling),
            "mesh.slang does not declare `{spelling}`; {name} has drifted from this \
             module's copy and the paper's constant is now whatever the shader says"
        );
    }
    assert!(
        source.contains(SPECULAR_AA_KERNEL),
        "mesh.slang does not carry this exact function, so what the frame filters is \
         no longer the kernel this crate names:\n{SPECULAR_AA_KERNEL}"
    );

    // Each `[shader("` opens a stage and the next one ends it, so a chunk
    // is one entry point's attribute, signature and body.
    let stage_of = |entry: &str| {
        source
            .split("[shader(\"")
            .find(|chunk| chunk.contains(entry))
            .unwrap_or_else(|| panic!("mesh.slang declares no stage `{entry}`"))
            .to_owned()
    };
    assert!(
        stage_of("FragmentOutput fragmentMain(").contains(SPECULAR_AA_APPLIED),
        "`fragmentMain` declares the kernel and never widens its lobe with it, so the \
         regularisation is arithmetic nothing reads:\n{SPECULAR_AA_APPLIED}"
    );
    for entry in [
        "void depthMaskedFragmentMain(",
        "RsmOutput rsmFragmentMain(",
    ] {
        assert!(
            !stage_of(entry).contains("specular_aa_kernel("),
            "`{entry}` evaluates no specular lobe, so a kernel there is a derivative \
             taken for nothing"
        );
    }
}

/// Every shader that declares `GpuMesh` declares **all fourteen** of its
/// scalars, and the flags word last.
///
/// Four files read that table — the two raster paths, the cull pass and the
/// draw-argument pass — and only the raster ones read the new word. The
/// other two have to declare it all the same: a row short of a member puts
/// every *element after it* at the wrong offset, so a cull pass reading a
/// 52-byte row out of a 56-byte table culls the second mesh in the scene
/// against the first mesh's bounding box. Nothing anywhere reports that; the
/// frame simply loses geometry, and only for a scene with more than one
/// resident mesh.
#[test]
fn every_shader_that_reads_the_mesh_table_declares_the_flags_word() {
    for (name, source) in [
        ("mesh.slang", include_str!("../../../shaders/mesh.slang")),
        (
            "mesh_cluster.slang",
            include_str!("../../../shaders/mesh_cluster.slang"),
        ),
        ("cull.slang", include_str!("../../../shaders/cull.slang")),
        (
            "draw_gen.slang",
            include_str!("../../../shaders/draw_gen.slang"),
        ),
    ] {
        let at = source
            .find("struct GpuMesh\n{")
            .unwrap_or_else(|| panic!("{name} declares no GpuMesh"));
        let body = &source[at..];
        let end = body
            .find("\n};")
            .unwrap_or_else(|| panic!("{name}'s GpuMesh never ends"));
        let body = &body[..end];
        // The scalars, in order, with the comments stripped: what the row
        // has to be for the CPU's `MESH_ENTRY_STRIDE` bytes to land on the
        // members this file names.
        let scalars: Vec<&str> = body
            .lines()
            .map(str::trim)
            .filter(|line| line.ends_with(';'))
            .collect();
        assert_eq!(
            scalars.len(),
            MESH_ENTRY_STRIDE / 4,
            "{name}'s GpuMesh declares {} scalars and the row is {MESH_ENTRY_STRIDE} bytes",
            scalars.len()
        );
        assert_eq!(
            scalars.last().copied(),
            Some("uint flags;"),
            "{name}'s GpuMesh must end with the flags word, or every member before it moves"
        );
    }
}

/// Both shaders that declare `GpuMaterial` declare **every one** of its
/// members, and the two page words in the halves the host packs them into.
///
/// `mesh_cluster.slang` reads no material at all — its copy exists because
/// the binding is in a layout its pipeline shares — which is exactly why it
/// is the one that would drift: nothing it draws would look different, and
/// the *fragment* stage reading the table is `mesh.slang`'s. What a short
/// row there costs is the layout check, and after that the table itself.
#[test]
fn every_shader_that_declares_a_material_row_declares_the_whole_row() {
    for (name, source) in [
        ("mesh.slang", include_str!("../../../shaders/mesh.slang")),
        (
            "mesh_cluster.slang",
            include_str!("../../../shaders/mesh_cluster.slang"),
        ),
    ] {
        let at = source
            .find("struct GpuMaterial\n{")
            .unwrap_or_else(|| panic!("{name} declares no GpuMaterial"));
        let body = &source[at..];
        let end = body
            .find("\n};")
            .unwrap_or_else(|| panic!("{name}'s GpuMaterial never ends"));
        let members: Vec<&str> = body[..end]
            .lines()
            .map(str::trim)
            .filter(|line| line.ends_with(';'))
            .collect();
        // A `float4` and then scalars over `MATERIAL_STRIDE` bytes, of
        // which the vector is four words and so one member.
        assert_eq!(
            members.len(),
            MATERIAL_STRIDE / 4 - 3,
            "{name}'s GpuMaterial declares {} members: {members:?}",
            members.len()
        );
        assert_eq!(members.first().copied(), Some("float4 base_color;"));
        for expected in [
            "uint color_normal_pages;",
            "uint mro_emissive_pages;",
            "float normal_scale;",
            "float alpha_cutoff;",
            "uint flags;",
            "float specular_f0_r;",
            "float specular_f0_g;",
            "float specular_f0_b;",
            "float specular_f90;",
        ] {
            assert!(
                members.contains(&expected),
                "{name}'s GpuMaterial is missing `{expected}`, so every member after where \
                 it belongs is read out of the wrong bytes"
            );
        }
    }
}

/// **A normal taken through `normal_basis` stays perpendicular to its
/// surface under a non-uniform scale; one taken through the bare 3×3 does
/// not.**
///
/// The observable is the dot product of the shaded world normal with a
/// world-space *tangent* of the face it came off. A normal is defined by
/// being perpendicular to those, so that dot is zero for a correct normal
/// under any transform, and the vector `fragmentMain` hands to `dot(N, L)`
/// is exactly this one. Nothing in this workspace can read it off a pixel —
/// this crate has no backend and `crcbl-render`'s tests have none either —
/// so this evaluates the shader's rule rather than the shader.
///
/// The case is `Scene::Ao`'s own `6 × 2 × 1.6` under a rotation, on a face
/// that is not axis aligned. Both halves are needed to see the bug at all:
/// an axis-aligned scale leaves an axis-aligned normal on its own axis,
/// which is why the engine's own troughs shade correctly today and why the
/// false claim survived. A glTF node with a rotation and a scale is the
/// shipped case that does not — `crcbl_scene::gltf_render` reports one as a
/// `scale` skip.
///
/// Four assertions, and the first two are what stop the third passing on a
/// rule that does nothing.
#[test]
fn the_normal_basis_keeps_a_normal_perpendicular_under_a_non_uniform_scale() {
    let model = glam::Mat4::from_quat(glam::Quat::from_axis_angle(
        glam::Vec3::new(0.3, 0.8, 0.5).normalize(),
        0.7,
    )) * glam::Mat4::from_scale(glam::Vec3::new(6.0, 2.0, 1.6));
    let basis = glam::Mat3::from_mat4(model);
    let built = normal_basis(basis);

    // 1. The cross-product spelling really is the cofactor matrix, checked
    //    against `det * inverse^T` — which glam computes a different way, so
    //    a transposed or miscycled row cannot agree with it by accident.
    let reference = basis.inverse().transpose() * basis.determinant();
    for (index, (a, b)) in built
        .to_cols_array()
        .iter()
        .zip(reference.to_cols_array().iter())
        .enumerate()
    {
        assert!(
            (a - b).abs() < 1e-3 * b.abs().max(1.0),
            "element {index} of the cofactor matrix is {a}, not {b}"
        );
    }

    // An oblique face, of the kind the pyramid has and the open box does
    // not, and two independent directions in its tangent plane.
    let normal = glam::Vec3::new(0.9, 0.8, 0.9).normalize();
    let u = normal.cross(glam::Vec3::X).normalize();
    let v = normal.cross(u).normalize();
    let bare = (basis * normal).normalize();
    let corrected = (built * normal).normalize();

    let mut worst_bare = 0.0f32;
    for tangent in [u, v] {
        let world_tangent = (basis * tangent).normalize();
        worst_bare = worst_bare.max(bare.dot(world_tangent).abs());
        // 3. The corrected normal is perpendicular to the transformed
        //    surface, which is the property the whole change is for.
        assert!(
            corrected.dot(world_tangent).abs() < 1e-6,
            "`normal_basis` left the normal {} off perpendicular",
            corrected.dot(world_tangent)
        );
    }
    // 2. And the bare 3×3 is a long way off it, so the check above has
    //    something it could fail.
    assert!(
        worst_bare > 0.5,
        "the bare 3×3 leaves the normal only {worst_bare} off perpendicular here, so this \
         case cannot tell the two rules apart"
    );

    // 4. **The identity is its own cofactor matrix, exactly.** This is why
    //    the change moved no golden image: `apps/lantern`, `apps/quarry` and
    //    `crcbl::screenshot`'s dunes patch all place their instances at the
    //    identity, so the vertex stage writes the numbers it always wrote.
    assert_eq!(
        normal_basis(glam::Mat3::IDENTITY).to_cols_array(),
        glam::Mat3::IDENTITY.to_cols_array()
    );

    // And the two other shapes the committed goldens are drawn with: a
    // uniform scale, and an axis-aligned scale on an axis-aligned normal.
    // Both give a *normalized* normal equal to the one the bare 3×3 gave,
    // which is the rest of that no-rebless claim.
    for scale in [
        glam::Vec3::splat(8.0),
        glam::Vec3::new(6.0, 2.0, 1.6),
        glam::Vec3::splat(0.3),
    ] {
        let diagonal = glam::Mat3::from_diagonal(scale);
        let cofactor = normal_basis(diagonal);
        for axis in [glam::Vec3::X, glam::Vec3::Y, glam::Vec3::Z] {
            for face in [axis, -axis] {
                assert_eq!(
                    (cofactor * face).normalize(),
                    (diagonal * face).normalize(),
                    "a {scale:?} scale moved the {face:?} face's normal"
                );
            }
        }
    }
}
