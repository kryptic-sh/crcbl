//! Byte layouts and constants `mesh.slang` declares.

use super::super::*;
use super::shader_float;
use crate::probe::{PROBE_VOLUME_BYTES, ProbeVolume};

/// [`DECLARED_BINDINGS`] is what `mesh.slang` actually declares.
///
/// Parsed out of the source rather than mirrored by hand a second time: a
/// second hand-written copy would need a third thing to hold *it* together,
/// which is the regress this constant exists to end. Set 0 only — a
/// `[[vk::binding(n, 1)]]` would belong to a different layout.
#[test]
fn the_declared_bindings_are_the_ones_mesh_slang_declares() {
    const SOURCE: &str = include_str!("../../../shaders/mesh.slang");

    let declared: Vec<u32> = SOURCE
        .lines()
        .filter_map(|line| {
            let rest = line.trim().strip_prefix("[[vk::binding(")?;
            let (number, tail) = rest.split_once(',')?;
            tail.trim_start().strip_prefix("0)]]")?;
            number.trim().parse().ok()
        })
        .collect();

    assert!(
        !declared.is_empty(),
        "no `[[vk::binding(n, 0)]]` was found in mesh.slang at all, so this guard is \
         matching on a spelling the shader no longer uses and is holding nothing"
    );
    assert_eq!(
        declared, DECLARED_BINDINGS,
        "mesh.slang's set-0 bindings and `DECLARED_BINDINGS` disagree. A binding added to \
         the shader has to be added here and to `forward_e2e::depth_probe`'s hand-written \
         layout, or that suite segfaults on a software adapter with nothing naming the \
         descriptor"
    );
}

/// A shader whose `shadow_view_proj` array is longer than the CPU's reads
/// `cascade_far` as the tail of a matrix and `shadow_params` as a split
/// distance; one that is shorter leaves the last cascade's matrix
/// unwritten. Both render a picture.
#[test]
fn the_cascade_count_matches_the_one_the_shaders_declare() {
    let mesh = include_str!("../../../shaders/mesh.slang");
    let cluster = include_str!("../../../shaders/mesh_cluster.slang");
    // The two that size arrays in the block, so both files must agree.
    for declaration in [
        format!("static const uint SHADOW_CASCADES = {SHADOW_CASCADES};"),
        format!("static const uint SHADOW_LIGHT_TILES = {SHADOW_LIGHT_TILES};"),
        format!("static const uint SHADOW_ATLAS_TILES = {SHADOW_ATLAS_TILES};"),
    ] {
        for (name, source) in [("mesh.slang", mesh), ("mesh_cluster.slang", cluster)] {
            assert!(
                source.contains(&declaration),
                "{name} does not declare `{declaration}`; a block sized differently on the \
                 two sides puts every member after it at the wrong offset"
            );
        }
    }
    // What is left of the atlas's geometry on the sampling side. The grid's
    // two extents went with topic 45's allocator rung — a
    // slot's place is a rectangle the host hands over in
    // `shadow_atlas_rect` — and the tile's own side went with the priority
    // rung, because a map is no longer always a whole root cell and the one
    // it landed in is read out of that same rectangle.
    // The face count is what is left of it, and only the sampling side reads
    // it: it is how far apart two of a point light's tiles are, so a shader
    // that thought a point light had five faces would sample another light's
    // map for the sixth — a picture, and a plausible one.
    let declaration = format!("static const uint SHADOW_POINT_FACES = {SHADOW_POINT_FACES};");
    assert!(
        mesh.contains(&declaration),
        "mesh.slang does not declare `{declaration}`; the atlas's geometry has drifted"
    );
    assert!(
        !mesh.contains("static const float SHADOW_TILE"),
        "mesh.slang declares a whole cell's side again. Every bias in that file is \
         denominated in the texels of the map being sampled, and since the priority \
         rung a map may be a halving of a cell — a constant there under-biases every \
         demoted light by exactly the factor it was demoted by, which is acne on that \
         light's receivers and on no other's"
    );
    // Not atlas geometry but the same kind of number: the cascade's depth
    // range, which `crcbl_render::shadow::cascade_matrix` builds and
    // `sun_penumbra_texels` inverts. A shader holding a different one sizes
    // every penumbra by the ratio between the two — a picture, and a
    // plausible one, since no frame says how wide a penumbra should be.
    // The tile clear's depth, read off the shader rather than restated: the
    // pass's own `LoadOp::Clear` writes `crcbl_hal::depth::CLEAR` and this
    // stage writes this, and a frame that keeps some tiles uses both — so
    // two different values are a tile that reads as "nothing stored" on one
    // path and as a caster at the near plane on the other.
    assert_eq!(
        shader_float(mesh, "SHADOW_ATLAS_CLEAR_DEPTH"),
        SHADOW_ATLAS_CLEAR_DEPTH,
        "mesh.slang clears a tile to a depth this crate does not declare"
    );
    let reach = format!("static const float SHADOW_CASTER_REACH = {SHADOW_CASTER_REACH:?};");
    assert!(
        mesh.contains(&reach),
        "mesh.slang does not declare `{reach}`, so the blocker search is inverting a box \
         the host does not build"
    );
    const {
        assert!(
            SHADOW_CASCADES >= 1 && SHADOW_CASCADES <= 4,
            "cascade_far is one float4, so it can name at most four splits, and a shadow pass \
             with no cascades is not a shadow pass"
        );
    }
}

#[test]
fn the_uniform_block_matches_the_offsets_slangc_emits() {
    assert_eq!(
        FRAME_UNIFORMS_SIZE, 1840,
        "at two cascades, fourteen light tiles, four probe levels and \
         sixteen atlas rectangles"
    );
    // `OpMemberDecorate %FrameUniforms_std140 n Offset …` — 0, 64, 80, 96,
    // 224, 240, 256, 272, 1168, 1184, 1200, 1264, 1328, 1392, 1408, 1424,
    // 1440, 1456, 1472, 1488, 1552, 1568, 1824 — and
    // `OpDecorate %_arr_mat4v4float_int_2 ArrayStride 64` beside
    // `%_arr_mat4v4float_int_14`, which is the light array's own length,
    // `%_arr_v4float_int_4 ArrayStride 16` beside `%_arr_v4uint_int_4`,
    // which are a probe level array's, and `%_arr_v4float_int_16
    // ArrayStride 16`, which is the atlas rectangles'. Five of the middle
    // rows are the clipmap header's — the counts, the level row and the
    // three per-level arrays — which this side writes as one group; then
    // the fog's two and the sky's three.
    // Read out of `spirv/mesh.spv` with `spirv-dis`, not derived from the
    // arithmetic below — that is the point of them.
    let cascades = 64 * SHADOW_CASCADES;
    let lights = 64 * SHADOW_LIGHT_TILES;
    let rects = 16 * SHADOW_ATLAS_TILES;
    let offsets = [
        0usize,
        64,
        80,
        96,
        96 + cascades,
        112 + cascades,
        128 + cascades,
        144 + cascades,
        144 + cascades + lights,
        144 + cascades + lights + PROBE_VOLUME_BYTES,
        160 + cascades + lights + PROBE_VOLUME_BYTES,
        176 + cascades + lights + PROBE_VOLUME_BYTES,
        // The sky's first row, spelled through the constant a second crate
        // reads it at rather than as a number here: the gap check below
        // pins it against the two rows either side, which are read out of
        // the disassembly like every other entry.
        SKY_SH_R_OFFSET,
        208 + cascades + lights + PROBE_VOLUME_BYTES,
        224 + cascades + lights + PROBE_VOLUME_BYTES,
        240 + cascades + lights + PROBE_VOLUME_BYTES,
        304 + cascades + lights + PROBE_VOLUME_BYTES,
        320 + cascades + lights + PROBE_VOLUME_BYTES,
        320 + cascades + lights + PROBE_VOLUME_BYTES + rects,
    ];
    let sizes = [
        64usize,
        16,
        16,
        cascades,
        16,
        16,
        16,
        lights,
        PROBE_VOLUME_BYTES,
        16,
        16,
        16,
        16,
        16,
        16,
        64,
        16,
        rects,
        16,
    ];
    for (index, (offset, size)) in offsets.iter().zip(&sizes).enumerate() {
        assert_eq!(
            offset + size,
            offsets
                .get(index + 1)
                .copied()
                .unwrap_or(FRAME_UNIFORMS_SIZE),
            "member {index} is followed by a gap the CPU side does not write"
        );
    }

    // A different value per member, and a different one per *cascade*: a
    // `to_bytes` that wrote one matrix twice would pass a test whose
    // cascades were equal, and the cascade array is the member this block
    // grew.
    let mut shadow_view_proj = [[0.0f32; 16]; SHADOW_CASCADES];
    for (index, matrix) in shadow_view_proj.iter_mut().enumerate() {
        *matrix = [7.0 + index as f32; 16];
    }
    // The same again for the light slots, and in a range nothing above uses:
    // a `to_bytes` that wrote the cascade array where the light array goes
    // would otherwise pass on values that happened to be equal.
    let mut light_view_proj = [[0.0f32; 16]; SHADOW_LIGHT_TILES];
    for (index, matrix) in light_view_proj.iter_mut().enumerate() {
        *matrix = [50.0 + index as f32; 16];
    }
    let uniforms = FrameUniforms {
        view_proj: [1.0; 16],
        camera_position: [3.0; 4],
        ambient: [6.0; 4],
        shadow_view_proj,
        cascade_far: [20.0; 4],
        shadow_params: [30.0; 4],
        cluster_grid: [41, 42, 43, 44],
        light_view_proj,
        probes: ProbeVolume {
            origin: [60.0, 61.0, 62.0],
            inv_spacing: [63.0, 64.0, 65.0],
            counts: [2, 3, 4],
            levels: 1,
            steps: crate::probe::ProbeSteps::default(),
        },
        lod_params: [70.0, 71.0, 72.0, 73.0],
        fog_params: [80.0, 81.0, 82.0, 83.0],
        fog_color: [90.0, 91.0, 92.0, 93.0],
        sky_sh_r: [100.0, 101.0, 102.0, 103.0],
        sky_sh_g: [110.0, 111.0, 112.0, 113.0],
        sky_sh_b: [120.0, 121.0, 122.0, 123.0],
        // A range nothing above uses, and every lane of it filled: a
        // `to_bytes` that wrote `view_proj` here — which is what a renderer
        // that forgot to advance the camera's history would upload — is the
        // one mistake this member has, and equal values would hide it.
        previous_view_proj: core::array::from_fn(|lane| 130.0 + lane as f32),
        vertex_pool: [150, 151, 152, 153],
        // A distinct value per slot *and* per lane, in a range nothing
        // above uses: a rectangle is four numbers of one width, so a writer
        // that transposed the scale and the offset, or wrote one slot's row
        // into another's, would put a map somewhere plausible in the atlas
        // and equal values would hide both.
        shadow_atlas_rect: core::array::from_fn(|slot| {
            core::array::from_fn(|lane| 200.0 + 4.0 * slot as f32 + lane as f32)
        }),
        // A distinct value per lane, in a range nothing above uses and one
        // no real frame carries: the two modes and the column are three
        // `uint`s of one width, and a writer that put the far side's mode
        // in the near side's lane would draw a seam with its halves the
        // wrong way round — a picture, and one only this ordering catches.
        shadow_filter: [300, 301, 302, 303],
    };
    let bytes = uniforms.to_bytes();
    let at = |offset: usize| f32::from_le_bytes(bytes[offset..offset + 4].try_into().expect("4"));
    let word_at =
        |offset: usize| u32::from_le_bytes(bytes[offset..offset + 4].try_into().expect("4"));
    assert_eq!(at(0), 1.0, "view_proj at offset 0");
    assert_eq!(at(64), 3.0, "camera_position at offset 64");
    assert_eq!(at(80), 6.0, "ambient at offset 80");
    for index in 0..SHADOW_CASCADES {
        assert_eq!(
            at(96 + 64 * index),
            7.0 + index as f32,
            "shadow_view_proj[{index}] at offset {}",
            96 + 64 * index
        );
    }
    assert_eq!(at(96 + cascades), 20.0, "cascade_far");
    assert_eq!(at(112 + cascades), 30.0, "shadow_params");
    // Every lane, not just the first: the grid's three numbers are all
    // `uint`s of the same width and would permute silently — a fragment
    // reading the slice count as the tile stride is a picture, not an error.
    for (lane, expected) in [41u32, 42, 43, 44].into_iter().enumerate() {
        assert_eq!(
            word_at(128 + cascades + lane * 4),
            expected,
            "cluster_grid lane {lane}"
        );
    }
    // And the light tiles, which sit **after** the integer member — the one
    // place `to_bytes` writes through a second cursor, and so the one place
    // a member could land on the wrong side of it.
    for index in 0..SHADOW_LIGHT_TILES {
        assert_eq!(
            at(144 + cascades + 64 * index),
            50.0 + index as f32,
            "light_view_proj[{index}] at offset {}",
            144 + cascades + 64 * index
        );
    }
    // And the clipmap header past the end of them, row by row: the counts
    // and their total, the level row, and then a `std140` row per level for
    // the origin and for the reciprocal spacing, each with a padding lane.
    let probes = 144 + cascades + lights;
    assert_eq!(
        [
            word_at(probes),
            word_at(probes + 4),
            word_at(probes + 8),
            word_at(probes + 12)
        ],
        [2, 3, 4, 24],
        "the probe grid's counts and the rows the whole clipmap holds"
    );
    assert_eq!(
        [word_at(probes + 16), word_at(probes + 20)],
        [1, 24],
        "the live level count and the rows one level holds"
    );
    // Level 0's rows are the fields the volume was given, unchanged: the
    // offset a coarser level is placed by is a multiplication by zero
    // there, which is what makes a one-level volume the grid it was.
    assert_eq!(
        [at(probes + 32), at(probes + 36), at(probes + 40)],
        [60.0, 61.0, 62.0],
        "level 0's origin"
    );
    assert_eq!(
        [
            at(probes + 32 + 16 * crate::probe::PROBE_LEVELS),
            at(probes + 36 + 16 * crate::probe::PROBE_LEVELS),
            at(probes + 40 + 16 * crate::probe::PROBE_LEVELS)
        ],
        [63.0, 64.0, 65.0],
        "level 0's reciprocal spacing"
    );
    // And the selection numbers past the header, which is where the block
    // now ends. Every lane, because all four are `float`s of one width and
    // a permutation between the two budgets is an overlay whose ramp is
    // anchored on the wrong one — a picture, not an error.
    let lod = probes + PROBE_VOLUME_BYTES;
    assert_eq!(
        [at(lod), at(lod + 4), at(lod + 8), at(lod + 12)],
        [70.0, 71.0, 72.0, 73.0],
        "the selection numbers"
    );
    // And the two fog rows past them, which is where the block now ends.
    // Every lane again: the density, the falloff and the reference height
    // are three `float`s of one width, and a permutation between them is a
    // frame that fogs by the wrong law rather than one that fails.
    let fog = lod + 16;
    assert_eq!(
        [at(fog), at(fog + 4), at(fog + 8), at(fog + 12)],
        [80.0, 81.0, 82.0, 83.0],
        "the fog parameters"
    );
    assert_eq!(
        [at(fog + 16), at(fog + 20), at(fog + 24), at(fog + 28)],
        [90.0, 91.0, 92.0, 93.0],
        "the fog colour"
    );
    // And the sky's three rows past them, which is where the block now
    // ends. Every lane once more, and here the reason is sharper than
    // elsewhere: all twelve numbers are coefficients of one basis, so a
    // channel written into the wrong row is a sky of the wrong colour and a
    // lane written into the wrong slot is a sky lit from the wrong
    // direction. Neither is an error anything would raise.
    let sky = fog + 32;
    for (row, base) in [(0usize, 100.0f32), (1, 110.0), (2, 120.0)] {
        let at_row = sky + row * 16;
        assert_eq!(
            [at(at_row), at(at_row + 4), at(at_row + 8), at(at_row + 12)],
            [base, base + 1.0, base + 2.0, base + 3.0],
            "the sky's spherical-harmonic row {row}"
        );
    }
    // And the previous frame's camera past them, which is where the block
    // now ends. Lane by lane, because a matrix written transposed or one
    // column short is a reprojection that lands every pixel somewhere
    // plausible and wrong — and no picture of a still scene tells it from
    // the right one.
    let previous = sky + 48;
    for lane in 0..16 {
        assert_eq!(
            at(previous + lane * 4),
            130.0 + lane as f32,
            "lane {lane} of the previous frame's view-projection"
        );
    }
    // And the pool's boundary past that, which is where the block now ends.
    // Every lane, though only `x` is read: three `uint`s of padding written
    // as something else would be a block whose *size* the two sides agree
    // about and whose tail the shader is free to read.
    let pool = previous + 64;
    for (lane, expected) in [150u32, 151, 152, 153].into_iter().enumerate() {
        assert_eq!(
            word_at(pool + lane * 4),
            expected,
            "vertex_pool lane {lane}"
        );
    }
    // And the atlas's rectangles past that, which is where the block now
    // ends. Slot by slot and lane by lane, because a rectangle is four
    // `float`s of one width: a scale swapped with an offset puts a map in
    // the corner of the atlas at four times its size, and a slot's row
    // written into another slot's samples another light's map — both
    // pictures, and neither an error.
    let atlas = pool + 16;
    for slot in 0..SHADOW_ATLAS_TILES {
        let row = atlas + slot * 16;
        let base = 200.0 + 4.0 * slot as f32;
        assert_eq!(
            [at(row), at(row + 4), at(row + 8), at(row + 12)],
            [base, base + 1.0, base + 2.0, base + 3.0],
            "the atlas rectangle of slot {slot}"
        );
    }
    // And the filter selector past them, which is where the block now ends.
    // Every lane, on the rectangles' terms: three `uint`s of one width
    // permute silently, and a near side drawn with the far side's filter is
    // a comparison with its halves swapped.
    let filter = atlas + 16 * SHADOW_ATLAS_TILES;
    for (lane, expected) in [300u32, 301, 302, 303].into_iter().enumerate() {
        assert_eq!(
            word_at(filter + lane * 4),
            expected,
            "shadow_filter lane {lane}"
        );
    }
    assert_eq!(
        filter + 16,
        FRAME_UNIFORMS_SIZE,
        "the filter selector is not what ends the block"
    );
}

/// The offsets `slangc` actually emitted for `GpuInstance`, read out of the
/// disassembly. The trailing ids are all the same width and would silently
/// permute — a mesh id read as a material id is a picture, not a crash, and
/// a base vertex read as the previous frame's is a motion field that looks
/// plausible — so the byte each lands on is pinned rather than assumed.
#[test]
fn the_instance_layout_matches_the_offsets_slangc_emits() {
    // `OpDecorate %_runtimearr_GpuInstance_std430 ArrayStride 176`, and
    // `OpMemberDecorate %GpuInstance_std430 n Offset …`.
    assert_eq!(INSTANCE_STRIDE, 176);
    assert_eq!(
        INSTANCE_STRIDE % 16,
        0,
        "a std430 struct containing a float4x4 is 16-byte aligned, so its \
         stride must be a multiple of 16 or every element after the first \
         lands short"
    );

    let instance = GpuInstance {
        transform: [1.0; 16],
        previous_transform: [7.0; 16],
        mesh: 2,
        material: 3,
        sector: 4,
        flags: 5,
        base_vertex: 6,
        previous_base_vertex: 7,
        bounds_min: [8.0, 9.0, 10.0],
        bounds_max: [11.0, 12.0, 13.0],
    };
    let bytes = instance.to_bytes();
    assert_eq!(bytes.len(), INSTANCE_STRIDE);
    let float_at =
        |offset: usize| f32::from_le_bytes(bytes[offset..offset + 4].try_into().expect("4"));
    let uint_at =
        |offset: usize| u32::from_le_bytes(bytes[offset..offset + 4].try_into().expect("4"));
    assert_eq!(float_at(0), 1.0, "transform at offset 0");
    assert_eq!(float_at(60), 1.0, "and it is 64 bytes wide");
    assert_eq!(float_at(64), 7.0, "previous_transform at offset 64");
    assert_eq!(float_at(124), 7.0, "and it is 64 bytes wide too");
    assert_eq!(uint_at(128), 2, "mesh at offset 128");
    assert_eq!(uint_at(132), 3, "material at offset 132");
    assert_eq!(uint_at(136), 4, "sector at offset 136");
    assert_eq!(uint_at(140), 5, "flags at offset 140");
    assert_eq!(uint_at(144), 6, "base_vertex at offset 144");
    assert_eq!(uint_at(148), 7, "previous_base_vertex at offset 148");
    for (lane, value) in [8.0, 9.0, 10.0, 11.0, 12.0, 13.0].into_iter().enumerate() {
        assert_eq!(
            float_at(152 + 4 * lane),
            value,
            "bounds lane {lane} at offset {}",
            152 + 4 * lane
        );
    }
    // The box's last lane is the record's last four bytes: no tail is left
    // for a target to round up or not, which is what keeps the DXIL stride
    // equal to the other three without declared padding.
    assert_eq!(152 + 6 * 4, INSTANCE_STRIDE, "the box ends the record");

    // And the decode agrees with the encode, field for field — six `u32`s
    // in a row would permute silently, and this is what says they did not.
    assert_eq!(GpuInstance::from_bytes(&bytes), instance);
}

/// The base-vertex override is bit 1 of the flags word, it is not the
/// liveness bit, and a default record has neither.
///
/// The default is again the half that matters: an element nothing has
/// written must not read as "draw out of pool vertex 0", which is what a
/// sentinel in the field itself would have made it — see
/// [`GpuInstance::BASE_VERTEX_OVERRIDE`], where that choice is argued.
#[test]
fn a_default_instance_overrides_no_base_vertex() {
    assert_eq!(GpuInstance::BASE_VERTEX_OVERRIDE, 2);
    assert_eq!(
        GpuInstance::BASE_VERTEX_OVERRIDE & GpuInstance::LIVE,
        0,
        "the two bits are separate, or setting one would set the other"
    );
    assert_eq!(
        GpuInstance::default().flags & GpuInstance::BASE_VERTEX_OVERRIDE,
        0
    );
    assert_eq!(GpuInstance::default().base_vertex, 0);
    assert_eq!(GpuInstance::default().previous_base_vertex, 0);

    // And the bit survives the round trip through the bytes a shader reads,
    // beside a base a shader would resolve.
    let deformed = GpuInstance {
        flags: GpuInstance::LIVE | GpuInstance::BASE_VERTEX_OVERRIDE,
        base_vertex: 1024,
        ..GpuInstance::default()
    };
    let bytes = deformed.to_bytes();
    assert_eq!(
        u32::from_le_bytes(bytes[140..144].try_into().expect("4"))
            & GpuInstance::BASE_VERTEX_OVERRIDE,
        GpuInstance::BASE_VERTEX_OVERRIDE
    );
    assert_eq!(
        u32::from_le_bytes(bytes[144..148].try_into().expect("4")),
        1024
    );
    assert_eq!(GpuInstance::from_bytes(&bytes), deformed);
}

/// The box a cull tests is the record's own under `OWNS_BOUNDS`, none for
/// a skinned instance without it, and the mesh's otherwise — and the bit is
/// its own, clear in a default record.
#[test]
fn an_instance_culls_by_its_own_box_only_when_it_owns_one() {
    assert_eq!(
        GpuInstance::OWNS_BOUNDS
            & (GpuInstance::LIVE
                | GpuInstance::BASE_VERTEX_OVERRIDE
                | GpuInstance::MATERIAL_MODE_MASK
                | GpuInstance::HIDDEN_VIEWS_MASK
                | GpuInstance::CASTS_NO_SHADOW),
        0,
        "the bit overlaps another flag"
    );
    assert_eq!(GpuInstance::default().flags & GpuInstance::OWNS_BOUNDS, 0);
    let mesh = GpuMesh {
        bounds_min: [-1.0; 3],
        bounds_max: [1.0; 3],
        ..GpuMesh::default()
    };
    let own = ([4.0, 5.0, 6.0], [7.0, 8.0, 9.0]);
    let record = |flags| GpuInstance {
        flags: GpuInstance::LIVE | flags,
        bounds_min: own.0,
        bounds_max: own.1,
        ..GpuInstance::default()
    };
    assert_eq!(
        record(0).cull_bounds(&mesh),
        Some((mesh.bounds_min, mesh.bounds_max))
    );
    assert_eq!(
        record(GpuInstance::BASE_VERTEX_OVERRIDE).cull_bounds(&mesh),
        None
    );
    assert_eq!(
        record(GpuInstance::BASE_VERTEX_OVERRIDE | GpuInstance::OWNS_BOUNDS).cull_bounds(&mesh),
        Some(own)
    );
    assert_eq!(
        record(GpuInstance::OWNS_BOUNDS).cull_bounds(&mesh),
        Some(own)
    );

    // And `cull.slang` — the only shader that reads the box — tests the
    // same bit, beside the override it is weighed against.
    let cull = include_str!("../../../shaders/cull.slang");
    for declaration in [
        format!(
            "static const uint INSTANCE_OWNS_BOUNDS = {:#x};",
            GpuInstance::OWNS_BOUNDS
        ),
        format!(
            "static const uint INSTANCE_BASE_VERTEX_OVERRIDE = {};",
            GpuInstance::BASE_VERTEX_OVERRIDE
        ),
    ] {
        assert!(
            cull.contains(&declaration),
            "cull.slang must declare `{declaration}`"
        );
    }
}

/// The liveness bit is bit 0 of the flags word, and a default record does
/// not have it.
///
/// The default is the half that matters: an element nothing has written is
/// all zeroes, and this is what says such an element reads as *dead* rather
/// than as a live instance at the origin drawing mesh 0.
#[test]
fn a_default_instance_is_not_live() {
    assert_eq!(GpuInstance::LIVE, 1);
    assert_eq!(GpuInstance::default().flags & GpuInstance::LIVE, 0);
    assert_eq!(GpuInstance::default().to_bytes(), [0u8; INSTANCE_STRIDE]);

    // And the bit survives the round trip through the bytes a shader reads,
    // at the offset the layout test pins the flags word to.
    let live = GpuInstance {
        flags: GpuInstance::LIVE,
        ..GpuInstance::default()
    };
    let bytes = live.to_bytes();
    assert_eq!(
        u32::from_le_bytes(bytes[140..144].try_into().expect("4")),
        GpuInstance::LIVE
    );
    assert_eq!(GpuInstance::from_bytes(&bytes), live);
}

/// The transform is written the way `glam` produces a column-major matrix,
/// with no transpose — the same contract `FrameUniforms::view_proj` has,
/// and the one the shader header explains. A transposed instance transform
/// is a plausible picture rather than an obviously broken one.
#[test]
fn the_instance_transform_is_written_in_glam_order() {
    let mut transform = [0.0f32; 16];
    for (index, value) in transform.iter_mut().enumerate() {
        *value = index as f32;
    }
    let bytes = GpuInstance {
        transform,
        ..GpuInstance::default()
    }
    .to_bytes();
    for index in 0..16 {
        let at = index * 4;
        assert_eq!(
            f32::from_le_bytes(bytes[at..at + 4].try_into().expect("4")),
            index as f32,
            "element {index} did not land at byte {at}"
        );
    }
}

/// The record is a `float3` and five `uint`s, with no padding on either
/// side of the boundary the pool splits at.
#[test]
fn the_vertex_layout_is_two_streams_with_no_padding() {
    let bytes = cube_vertex_bytes();
    assert_eq!(POSITION_STRIDE, 3 * size_of::<f32>());
    assert_eq!(ATTRIBUTE_STRIDE, 5 * size_of::<u32>());
    assert_eq!(VERTEX_STRIDE, POSITION_STRIDE + ATTRIBUTE_STRIDE);
    assert_eq!(bytes.len(), CUBE_VERTEX_COUNT * VERTEX_STRIDE);
    assert_eq!(cube_vertices().len(), CUBE_VERTEX_COUNT);
    assert_eq!(cube_indices().len(), CUBE_INDEX_COUNT);
    assert_eq!(cube_index_bytes().len(), CUBE_INDEX_COUNT * 4);
}

/// **The UV lanes are the third attribute word**, and every mesh really
/// carries a coordinate that spans its layer.
///
/// Read out of the packed bytes rather than off the struct: the record is
/// built by two functions and one that dropped a field would produce a
/// buffer of the right *length* only by accident — and would silently give
/// every fragment the UV of the vertex after it. Both meshes are checked
/// because they are packed by two call sites.
///
/// Decoded through [`demo_uv_range`] the way the shader does, so what is
/// asserted is the coordinate a fragment actually receives rather than the
/// lanes on the way to it.
#[test]
fn every_vertex_carries_its_uv_in_the_third_attribute_word() {
    let range = demo_uv_range();
    for (name, vertices, bytes) in [
        ("cube", cube_vertices(), cube_vertex_bytes()),
        ("pyramid", pyramid_vertices(), pyramid_vertex_bytes()),
    ] {
        for (index, vertex) in vertices.iter().enumerate() {
            let at = index * VERTEX_STRIDE + POSITION_STRIDE + 8;
            let word = u32::from_le_bytes(bytes[at..at + 4].try_into().expect("four bytes"));
            assert_eq!(
                [word as u16, (word >> 16) as u16],
                vertex.uv0,
                "{name} vertex {index}'s uv is not at byte {at}"
            );
        }
        // And the coordinates actually span the layer rather than sitting
        // at one corner, which is what makes a page layer visible over a
        // whole face instead of as a single flat colour.
        let decoded: Vec<[f32; 2]> = vertices
            .iter()
            .map(|vertex| range.decode(vertex.uv0))
            .collect();
        for (axis, name_of) in [(0usize, "u"), (1, "v")] {
            let lane: Vec<f32> = decoded.iter().map(|uv| uv[axis]).collect();
            assert!(
                lane.contains(&0.0) && lane.contains(&1.0),
                "{name} never reaches both edges of the layer in {name_of}"
            );
        }
    }
}

/// The offsets `slangc` emitted for `DrawConstants`, read out of the
/// disassembly, and the padding that makes the block's width the same
/// number on both sides.
#[test]
fn the_draw_block_matches_the_offsets_slangc_emits() {
    // `OpMemberDecorate %DrawConstants_std140 n Offset …`: 0, 4, 8, 12.
    assert_eq!(DRAW_CONSTANTS_BYTES, 16);
    assert_eq!(
        DRAW_CONSTANTS_BYTES % 16,
        0,
        "std140 rounds a uniform block's size up to a multiple of 16, so a \
         block that is not one already is a block the shader and the CPU \
         disagree about the width of"
    );
    let bytes = DrawConstants {
        start_at: 1,
        mesh: 2,
        mesh_at: 3,
    }
    .to_bytes();
    let uint_at =
        |offset: usize| u32::from_le_bytes(bytes[offset..offset + 4].try_into().expect("4"));
    assert_eq!(uint_at(0), 1, "start_at at offset 0");
    assert_eq!(uint_at(4), 2, "mesh at offset 4");
    assert_eq!(uint_at(8), 3, "mesh_at at offset 8");
    assert_eq!(uint_at(12), 0, "the pad at 12 is written, and it is zero");
}

/// The offsets and the stride `slangc` actually emitted for `GpuMesh`, read
/// out of the disassembly. Nine scalars in a row would permute silently — a
/// base index read as a base vertex draws *something*, and a swapped bounds
/// corner culls a mesh that is on screen — so the byte each lands on is
/// pinned rather than assumed.
///
/// The stride is the half worth pinning hardest. A `std430` struct of
/// scalars is 4-byte aligned, so 36 is legal and so is any implementation
/// that rounded it to 48; the entry the CPU writes at `index * 36` and the
/// entry a shader reads at `index * 48` are the same for element 0 and
/// different for every element after it, which is the mesh-pool bug that
/// only a second resident can show.
#[test]
fn the_mesh_entry_layout_matches_the_offsets_slangc_emits() {
    // `OpDecorate %_runtimearr_GpuMesh_std430 ArrayStride 56`, and
    // `OpMemberDecorate %GpuMesh_std430 n Offset …`: 0, 4, 8, 12, 16, 20,
    // 24, 28, 32, 36, 40, 44, 48, 52. The WGSL and the MSL declare the same
    // fourteen scalars with no explicit alignment, which is the same
    // layout.
    assert_eq!(MESH_ENTRY_STRIDE, 56);

    let entry = GpuMesh {
        base_vertex: 24,
        base_index: 36,
        index_count: 18,
        bounds_min: [-1.0, -2.0, -3.0],
        bounds_max: [4.0, 5.0, 6.0],
        uv_range: UvRange {
            scale: [7.0, 8.0],
            offset: [9.0, 10.0],
        },
        flags: GpuMesh::MESH_AUTHORED_TANGENTS,
    };
    let bytes = entry.to_bytes();
    assert_eq!(bytes.len(), MESH_ENTRY_STRIDE);
    let uint_at =
        |offset: usize| u32::from_le_bytes(bytes[offset..offset + 4].try_into().expect("4"));
    let float_at =
        |offset: usize| f32::from_le_bytes(bytes[offset..offset + 4].try_into().expect("4"));
    assert_eq!(uint_at(0), 24, "base_vertex at offset 0");
    assert_eq!(uint_at(4), 36, "base_index at offset 4");
    assert_eq!(uint_at(8), 18, "index_count at offset 8");
    assert_eq!(float_at(12), -1.0, "bounds_min.x at offset 12");
    assert_eq!(float_at(16), -2.0, "bounds_min.y at offset 16");
    assert_eq!(float_at(20), -3.0, "bounds_min.z at offset 20");
    assert_eq!(float_at(24), 4.0, "bounds_max.x at offset 24");
    assert_eq!(float_at(28), 5.0, "bounds_max.y at offset 28");
    assert_eq!(float_at(32), 6.0, "bounds_max.z at offset 32");
    assert_eq!(float_at(36), 7.0, "uv_range.scale.x at offset 36");
    assert_eq!(float_at(40), 8.0, "uv_range.scale.y at offset 40");
    assert_eq!(float_at(44), 9.0, "uv_range.offset.x at offset 44");
    assert_eq!(float_at(48), 10.0, "uv_range.offset.y at offset 48");
    // **Appended, so every offset above is where it always was.** The flags
    // word is the row's fourteenth scalar and the only one the normal-map
    // slice added; a reader that put it anywhere else would move the UV
    // range the vertex stage decodes through.
    assert_eq!(
        uint_at(52),
        GpuMesh::MESH_AUTHORED_TANGENTS,
        "flags at offset 52"
    );

    // And the decode agrees with the encode, field for field.
    assert_eq!(GpuMesh::from_bytes(&bytes), entry);

    // An entry naming no mesh is all zeroes, which is the contract
    // `MeshPool::free` writes and the cull shader's `index_count == 0`
    // reads. The bounds are zero too, which is a degenerate box at the
    // origin — a shape the cull pass must never decide anything on.
    assert_eq!(GpuMesh::default().to_bytes(), [0u8; MESH_ENTRY_STRIDE]);
    assert_eq!(GpuMesh::default().index_count, 0);
    // **And a zeroed row says "no authored tangents"**, which is the whole
    // reason the bit is spelled that way round: a mesh nobody marked takes
    // the derivative frame, where the other polarity would have every
    // unmarked mesh sample its normal map through
    // `orthonormal_basis`' arbitrary axes.
    assert_eq!(GpuMesh::default().flags, 0);
    assert_eq!(GpuMesh::MESH_AUTHORED_TANGENTS, 1);
}

/// The offsets and the stride `slangc` actually emitted for `GpuMaterial`,
/// read out of the disassembly.
///
/// The stride is what this is really for. A `std430` struct whose members
/// are a vector and a run of scalars is the case an implementation is most
/// free to lay out differently from the sum of its parts, and a table the
/// CPU writes at one stride while a shader reads it at another agrees for
/// row 0 and for nothing after it — which is the second material, which is
/// the only reason the table exists at all.
#[test]
fn the_material_layout_matches_the_offsets_slangc_emits() {
    // `OpDecorate %_runtimearr_GpuMaterial_std430 ArrayStride 80`, and
    // `OpMemberDecorate %GpuMaterial_std430 0 Offset 0` / `1 Offset 16` /
    // `2 Offset 20` / `3 Offset 24` / `4 Offset 28` / `5 Offset 32` /
    // `6 Offset 36` / `7 Offset 40` / `8 Offset 44` / `9 Offset 48` /
    // `10 Offset 52` / `11 Offset 56` / `12 Offset 60` / `13 Offset 64` /
    // `14 Offset 68` / `15 Offset 72` / `16 Offset 76`.
    // Eighty with **no** padding: the alignment is the `float4`'s sixteen
    // and the scalar members after it land on exactly four more of them.
    // What the four page rows cost is two words, not four — see
    // `MATERIAL_STRIDE`, and `the_page_words_pack_two_layers_each` for the
    // pairing itself — and the dielectric specular is the last sixteen.
    assert_eq!(MATERIAL_STRIDE, 80);

    let material = GpuMaterial {
        base_color: [0.25, 0.5, 0.75, 1.0],
        base_color_texture: 3,
        metallic: 0.125,
        roughness: 0.375,
        tiling: GpuMaterial::TILING_PHYSICAL,
        tile_metres: 2.0,
        emissive: [1.5, 2.5, 3.5],
        normal_texture: 5,
        normal_scale: 0.75,
        metallic_roughness_occlusion_texture: 6,
        emissive_texture: 7,
        alpha_cutoff: 0.25,
        flags: 0x8000_0001,
        specular_f0: [0.0625, 0.125, 0.1875],
        specular_f90: 0.625,
    };
    let bytes = material.to_bytes();
    assert_eq!(bytes.len(), MATERIAL_STRIDE);
    let float_at =
        |offset: usize| f32::from_le_bytes(bytes[offset..offset + 4].try_into().expect("4"));
    let uint_at =
        |offset: usize| u32::from_le_bytes(bytes[offset..offset + 4].try_into().expect("4"));
    for (channel, expected) in material.base_color.iter().enumerate() {
        assert_eq!(
            float_at(channel * 4),
            *expected,
            "base_color[{channel}] at offset {}",
            channel * 4
        );
    }
    // **The base-colour and normal layers share offset 16, low half
    // first.** A row the CPU wrote at some other offset would still
    // round-trip through `from_bytes`, so this is asserted against the bytes
    // rather than against the decode.
    assert_eq!(uint_at(16) & 0xffff, 3, "base_color_texture at offset 16");
    assert_eq!(
        uint_at(16) >> 16,
        5,
        "normal_texture in offset 16's high half"
    );
    assert_eq!(float_at(20), 0.125, "metallic at offset 20");
    assert_eq!(float_at(24), 0.375, "roughness at offset 24");
    // **The tiling pair went into the padding the row had plus the twelve
    // `std430` rounded the size up by**, so the mode selector is at 28 and
    // the tile size at 32 — the offsets `slangc` decorates the shader's
    // struct with, checked against the bytes rather than the decode.
    assert_eq!(
        uint_at(28),
        GpuMaterial::TILING_PHYSICAL,
        "tiling at offset 28"
    );
    assert_eq!(float_at(32), 2.0, "tile_metres at offset 32");
    // **And the emissive triple is the three words that used to be
    // padding**, which is what says the row grew emission without any
    // earlier member moving. Three scalars, so their offsets are the sum of
    // their sizes rather than a vector's alignment.
    assert_eq!(float_at(36), 1.5, "emissive[0] at offset 36");
    assert_eq!(float_at(40), 2.5, "emissive[1] at offset 40");
    assert_eq!(float_at(44), 3.5, "emissive[2] at offset 44");
    // **The sixteen bytes §2's table sized the row for**: the other two page
    // rows in one word, the normal map's scale, the alpha cutoff and the
    // flags. Three of the five are read by nothing today and are pinned all
    // the same — the offsets test is what the rung that reads them will
    // trust, and a member sitting where nobody checked is exactly the drift
    // this test exists for.
    assert_eq!(
        uint_at(48) & 0xffff,
        6,
        "metallic_roughness_occlusion_texture at offset 48"
    );
    assert_eq!(
        uint_at(48) >> 16,
        7,
        "emissive_texture in offset 48's high half"
    );
    assert_eq!(float_at(52), 0.75, "normal_scale at offset 52");
    assert_eq!(float_at(56), 0.25, "alpha_cutoff at offset 56");
    assert_eq!(uint_at(60), 0x8000_0001, "flags at offset 60");
    // **The dielectric specular is appended after the flags**, so nothing
    // above it moved when it arrived.
    assert_eq!(float_at(64), 0.0625, "specular_f0[0] at offset 64");
    assert_eq!(float_at(68), 0.125, "specular_f0[1] at offset 68");
    assert_eq!(float_at(72), 0.1875, "specular_f0[2] at offset 72");
    assert_eq!(float_at(76), 0.625, "specular_f90 at offset 76");
    assert_eq!(GpuMaterial::from_bytes(&bytes), material);

    // A row nothing has written is black, not untinted — the contract the
    // type's docs state, and the one that makes a forgotten material
    // visible instead of harmless. Naming no page does not soften it: zero
    // times the `1.0` an unnamed page multiplies by is still zero.
    //
    // **And it is no longer all zeros**, which is the fact `NO_PAGE` going
    // out of band costs: the two page words are every bit set, the
    // dielectric specular is glTF's default and every other byte of the
    // row is zero. Pinned rather than relaxed, so a column that drifted
    // back in band shows up here.
    let cleared = GpuMaterial::default().to_bytes();
    let mut want = [0u8; MATERIAL_STRIDE];
    want[16..20].copy_from_slice(&0xFFFF_FFFFu32.to_le_bytes());
    want[48..52].copy_from_slice(&0xFFFF_FFFFu32.to_le_bytes());
    for at in [64, 68, 72] {
        want[at..at + 4].copy_from_slice(&GpuMaterial::DIELECTRIC_F0.to_le_bytes());
    }
    want[76..80].copy_from_slice(&1.0f32.to_le_bytes());
    assert_eq!(
        cleared, want,
        "a cleared row names no page in both page words, carries the neutral dielectric \
         specular and is zero everywhere else"
    );
    assert_eq!(GpuMaterial::default().base_color, [0.0; 4]);
    assert_eq!(
        GpuMaterial::default().base_color_texture,
        GpuMaterial::NO_PAGE
    );
    assert_eq!(GpuMaterial::UNTINTED.base_color, [1.0; 4]);
    assert_eq!(
        GpuMaterial::UNTINTED.base_color_texture,
        GpuMaterial::NO_PAGE,
        "the untextured material names no base-colour page"
    );
    // **Out of band, so no page can hold it.** A sentinel inside the range
    // of layer indices is one a page could grow to have, and then a
    // material meaning "no texture" would silently sample somebody's
    // layer — which is exactly what layer 0 was.
    assert_eq!(GpuMaterial::NO_PAGE, MAX_PAGE_LAYER + 1);
    assert_eq!(GpuMaterial::NO_PAGE, 0xFFFF);
    // **The untinted row is not every factor 1.0**, and a `roughness` of
    // 1.0 would be the fully diffuse extreme rather than the ordinary
    // painted surface the row is meant to be — see its docs.
    assert_eq!(GpuMaterial::UNTINTED.metallic, 0.0);
    assert_eq!(GpuMaterial::UNTINTED.roughness, 0.5);
    // **The untinted row samples the authored UV**, so it and every row
    // spread from it render exactly as they did before physical tiling — the
    // new mode is the added branch, not a replacement. Its `tile_metres` is
    // the one-metre default a row switched to physical tiling inherits.
    assert_eq!(GpuMaterial::UNTINTED.tiling, GpuMaterial::TILING_AUTHORED);
    assert_eq!(GpuMaterial::TILING_AUTHORED, 0);
    assert_eq!(GpuMaterial::UNTINTED.tile_metres, 1.0);
    assert_ne!(GpuMaterial::UNTINTED, GpuMaterial::default());
    // The zeroed row is authored-UV, so no unwritten material silently tiles
    // by world extent.
    assert_eq!(GpuMaterial::default().tiling, GpuMaterial::TILING_AUTHORED);
    // **And it names no page on any of the four rows**, which is what a
    // hand-written `Default` is for: the four columns are the only fields
    // whose neutral is not zero.
    assert_eq!(GpuMaterial::default().normal_texture, GpuMaterial::NO_PAGE);
    assert_eq!(
        GpuMaterial::default().metallic_roughness_occlusion_texture,
        GpuMaterial::NO_PAGE
    );
    assert_eq!(
        GpuMaterial::default().emissive_texture,
        GpuMaterial::NO_PAGE
    );
    assert_eq!(GpuMaterial::UNTINTED.normal_texture, GpuMaterial::NO_PAGE);
    // The untinted row's normal scale is glTF's own default, so a row spread
    // from it and pointed at a normal page gets the map as authored.
    assert_eq!(GpuMaterial::UNTINTED.normal_scale, 1.0);
    assert_eq!(GpuMaterial::UNTINTED.alpha_cutoff, 0.5);
    // **Neither the untinted row nor an unwritten one is masked**, which is
    // what makes the bit safe to add to a table full of rows written before
    // it existed: glTF's own `OPAQUE` is the absence of every bit, and every
    // such row already carries zero here.
    assert_eq!(GpuMaterial::UNTINTED.flags, 0);
    assert_eq!(
        GpuMaterial::UNTINTED.flags & GpuMaterial::ALPHA_MODE_MASK,
        0,
        "the untinted material is opaque"
    );
    assert_eq!(
        GpuMaterial::default().flags & GpuMaterial::ALPHA_MODE_MASK,
        0,
        "a row nobody wrote is opaque"
    );
    // **And single-sided, on the same argument**: glTF's own `doubleSided`
    // default is `false`, so a row written before the bit existed already
    // means what the specification means.
    assert_eq!(
        GpuMaterial::UNTINTED.flags & GpuMaterial::DOUBLE_SIDED,
        0,
        "the untinted material is back-face culled"
    );
    assert_eq!(
        GpuMaterial::default().flags & GpuMaterial::DOUBLE_SIDED,
        0,
        "a row nobody wrote is back-face culled"
    );
    // **The two mode bits are two bits and the mask is both of them**, or a
    // masked material and a double-sided one route into one bucket and the
    // renderer binds one pipeline for two modes.
    assert_eq!(GpuMaterial::ALPHA_MODE_MASK & GpuMaterial::DOUBLE_SIDED, 0);
    assert_eq!(
        GpuMaterial::MODE_MASK,
        GpuMaterial::ALPHA_MODE_MASK | GpuMaterial::DOUBLE_SIDED
    );
    // Every mode a row can carry survives the shift into an instance
    // record's own field, which is what makes the routing key round-trip.
    for mode in [
        0,
        GpuMaterial::ALPHA_MODE_MASK,
        GpuMaterial::DOUBLE_SIDED,
        GpuMaterial::MODE_MASK,
    ] {
        let row = GpuMaterial {
            flags: mode,
            ..GpuMaterial::UNTINTED
        };
        assert_eq!(row.mode(), mode, "the row reports the mode it carries");
        let instance = GpuInstance {
            flags: mode << GpuInstance::MATERIAL_MODE_SHIFT,
            ..GpuInstance::default()
        };
        assert_eq!(
            instance.material_mode(),
            mode,
            "a mode that did not survive the record's own field is one the scatter cannot \
             compare against a bucket's"
        );
    }
    // The bit rides in the flags word the layout above pinned at 60, so a
    // marked row differs from an unmarked one in the bytes the device reads
    // rather than only on the host.
    let masked = GpuMaterial {
        flags: GpuMaterial::ALPHA_MODE_MASK,
        ..GpuMaterial::UNTINTED
    };
    assert_ne!(masked.to_bytes(), GpuMaterial::UNTINTED.to_bytes());
    assert_eq!(GpuMaterial::from_bytes(&masked.to_bytes()), masked);

    // Two materials differing in nothing but their texture are different
    // rows, which is the whole of what the second column buys.
    let other = GpuMaterial {
        base_color_texture: 4,
        ..material
    };
    assert_ne!(other, material);
    assert_ne!(other.to_bytes(), bytes);
    // And the same for the row that shares its word: a normal page moved
    // without a base colour moved has to reach the device as a different
    // row, which is exactly what a pairing done wrong would lose.
    let perturbed = GpuMaterial {
        normal_texture: 9,
        ..material
    };
    assert_ne!(perturbed.to_bytes(), bytes);
    assert_eq!(
        GpuMaterial::from_bytes(&perturbed.to_bytes()).base_color_texture,
        material.base_color_texture,
        "the normal layer must not spill into the base-colour layer's half"
    );
}

/// The four page layers survive the two words they ride in, at the ends of
/// the range those halves can hold.
///
/// The pairing is the one thing about the row a reader cannot see from the
/// field declarations, and getting it wrong is silent: a layer index that
/// wrapped into its neighbour's half still names *a* layer, and the surface
/// shades with a texture nobody chose rather than failing.
#[test]
fn the_page_words_pack_two_layers_each() {
    let material = GpuMaterial {
        base_color_texture: MAX_PAGE_LAYER,
        normal_texture: 1,
        metallic_roughness_occlusion_texture: 0,
        emissive_texture: MAX_PAGE_LAYER,
        ..GpuMaterial::UNTINTED
    };
    let decoded = GpuMaterial::from_bytes(&material.to_bytes());
    assert_eq!(decoded.base_color_texture, MAX_PAGE_LAYER);
    assert_eq!(decoded.normal_texture, 1);
    assert_eq!(decoded.metallic_roughness_occlusion_texture, 0);
    assert_eq!(decoded.emissive_texture, MAX_PAGE_LAYER);

    // **Saturated, not wrapped.** An index past what sixteen bits hold is
    // a caller mistake either way; what this pins is that the mistake stays
    // a mistake. `MAX_PAGE_LAYER` is far past any page a device will let
    // this engine create, so the renderer's own row check refuses it — see
    // `MAX_PAGE_LAYER`, which is where that is argued.
    //
    // Two past, not one: one past `MAX_PAGE_LAYER` is `NO_PAGE` itself,
    // which is the value below.
    let past = GpuMaterial {
        base_color_texture: MAX_PAGE_LAYER + 2,
        normal_texture: MAX_PAGE_LAYER + 9,
        ..GpuMaterial::UNTINTED
    };
    let decoded = GpuMaterial::from_bytes(&past.to_bytes());
    assert_eq!(
        decoded.base_color_texture, MAX_PAGE_LAYER,
        "an index past the half saturates rather than naming no page at all"
    );
    assert_eq!(decoded.normal_texture, MAX_PAGE_LAYER);

    // **And the sentinel is not saturated**, which is the other half of the
    // same rule: it sits one past `MAX_PAGE_LAYER`, so a clamp written as a
    // plain `min` would turn every untextured row into one naming the
    // page's last layer, and the renderer would refuse a scene that is
    // perfectly well formed.
    let untextured = GpuMaterial {
        base_color_texture: GpuMaterial::NO_PAGE,
        normal_texture: GpuMaterial::NO_PAGE,
        metallic_roughness_occlusion_texture: GpuMaterial::NO_PAGE,
        emissive_texture: GpuMaterial::NO_PAGE,
        ..GpuMaterial::UNTINTED
    };
    let decoded = GpuMaterial::from_bytes(&untextured.to_bytes());
    assert_eq!(decoded.base_color_texture, GpuMaterial::NO_PAGE);
    assert_eq!(decoded.normal_texture, GpuMaterial::NO_PAGE);
    assert_eq!(
        decoded.metallic_roughness_occlusion_texture,
        GpuMaterial::NO_PAGE
    );
    assert_eq!(decoded.emissive_texture, GpuMaterial::NO_PAGE);
}

/// The shader declares the same `NO_PAGE` the host does.
///
/// **A wire agreement with nothing else holding it.** The constant decides
/// which materials read a page at all: drift it on one side and either every
/// untextured surface samples layer 0 — whatever that page happens to hold —
/// or every material naming layer `0xFFFF` early-outs. Neither is a compile
/// error on either side, and the frame it draws is plausible.
///
/// Matched against the source text rather than the compiled artifact, on
/// `ssao.rs`'s `the_bent_normal_length_matches_the_constant_the_shaders_declare`
/// pattern: the artifacts are generated from this file and `build.rs`
/// refuses a mismatch between them, so the source is the thing to pin.
///
/// # Sabotage
///
/// `mesh.slang`'s constant left at `0x0000u` while this one is `0xFFFF`,
/// artifacts regenerated. Red on 2026-09-06 with `"mesh.slang does not
/// declare `static const uint NO_PAGE = 0xffffu;`; the host's `NO_PAGE` and
/// the shader's have drifted, and every material naming no texture reads the
/// wrong page"`.
///
/// **And the device agrees it is not cosmetic.** Under that same sabotage,
/// `crcbl/tests/mesh_e2e/normal_map.rs`'s
/// `no_normal_map_returns_the_surface_normal_exactly_and_the_neutral_texel_does_not`
/// went red on radv the same day, reading `[0.61621094, 0.5029297,
/// 0.98583984]` where the surface normal is `[0.5, 0.5, 1.0]`: a row
/// carrying `0xFFFF` no longer early-outs, and the out-of-range layer the
/// fetch then asks for lands on somebody else's normal map rather than
/// failing.
#[test]
fn the_shader_declares_the_same_no_page_the_host_does() {
    let declaration = format!(
        "static const uint NO_PAGE = 0x{:04x}u;",
        GpuMaterial::NO_PAGE
    );
    let source = include_str!("../../../shaders/mesh.slang");
    assert!(
        source.contains(&declaration),
        "mesh.slang does not declare `{declaration}`; the host's `NO_PAGE` and the \
         shader's have drifted, and every material naming no texture reads the wrong \
         page"
    );
}

/// **The neutral dielectric specular is exactly the constant the lobe used
/// before the row carried one**, so no golden in the tree moves for it.
///
/// `mesh.slang` shaded every dielectric with the literal
/// [`GpuMaterial::DIELECTRIC_F0`] holds and Schlick's `F90` of one; the
/// rows every scene spreads from now hand the
/// lobe those numbers instead, and they have to be the same `f32`s for the
/// arithmetic to be the same. The shader still declares the literal, for
/// the diffuse weight it normalises by, and the two must agree.
///
/// **And the literal is not what single precision computes from the
/// IOR**, which is why [`GpuMaterial::DIELECTRIC_F0`] is spelled rather
/// than derived: the last assertion is that rounding, pinned so a later
/// "simplification" to the formula is caught here rather than by a golden.
#[test]
fn the_neutral_dielectric_specular_is_the_constant_the_lobe_used() {
    let declaration = format!(
        "static const float DIELECTRIC_F0 = {:?};",
        GpuMaterial::DIELECTRIC_F0
    );
    let source = include_str!("../../../shaders/mesh.slang");
    assert!(
        source.contains(&declaration),
        "mesh.slang does not declare `{declaration}`; the host's neutral reflectance and \
         the shader's have drifted, and a default row's diffuse weight is no longer one"
    );
    for row in [GpuMaterial::UNTINTED, GpuMaterial::default()] {
        assert_eq!(
            row.specular_f0.map(f32::to_bits),
            [0.04f32.to_bits(); 3],
            "a neutral row's F0 must be the literal the lobe used"
        );
        assert_eq!(
            row.specular_f90.to_bits(),
            1.0f32.to_bits(),
            "a neutral row's F90 must be Schlick's own one"
        );
    }
    let ior = 1.5f32;
    let ratio = (ior - 1.0) / (ior + 1.0);
    assert_ne!(
        (ratio * ratio).to_bits(),
        GpuMaterial::DIELECTRIC_F0.to_bits(),
        "the IOR formula in single precision is expected to round away from the literal"
    );
}

/// The shader reads each page layer out of the half
/// [`GpuMaterial::page_words`] packs it into.
///
/// **The one thing about the row that is invisible on both sides.** The four
/// layer indices ride two to a word, and nothing about a field declaration
/// says which half is which: a shader that read the halves the other way
/// round would shade every surface through a page the author named for
/// something else, and every host test here would still pass. The host end
/// is pinned against the bytes by
/// [`the_material_layout_matches_the_offsets_slangc_emits`]; this is the
/// shader end.
///
/// Matched against the source text rather than the compiled artifact, on
/// [`the_shader_declares_the_same_no_page_the_host_does`]'s terms: the
/// artifacts are generated from this file and `build.rs` refuses a mismatch
/// between them, so the source is the thing to pin.
///
/// # Sabotage
///
/// `mro_layer` returning `material.mro_emissive_pages >> 16` and
/// `emissive_layer` returning the masked half — the two swapped, which is
/// the mistake this exists for — with the artifacts regenerated so the
/// build accepts the source. Red on 2026-09-06 with `"mesh.slang does not
/// declare `uint mro_layer(GpuMaterial material)\n{\n    return
/// material.mro_emissive_pages & 0xffffu;\n}`, so its mro_layer does not
/// read the low half of mro_emissive_pages; the host packs the
/// metallic-roughness-occlusion layer there and the shader would sample
/// another page's layer number instead"`.
///
/// **The first draft of this test could not fail that sabotage**, and it is
/// worth writing down why: it matched each reader's *body* alone, and two
/// readers with their bodies swapped leave both strings in the file. Whole
/// functions is what makes the check a check.
#[test]
fn the_shader_reads_the_page_halves_the_host_packs() {
    let source = include_str!("../../../shaders/mesh.slang");
    // **The whole function, signature and body together.** Matching the
    // body alone would be a check that cannot fail for the one mistake this
    // exists to catch: two readers with their bodies swapped leave both
    // strings in the file, each in the other's function.
    //
    // The low half of each word, and the high half above it — the order
    // `page_words` writes and `from_bytes` reads back.
    for (reader, word, shift, packed) in [
        (
            "base_color_layer",
            "color_normal_pages",
            "& 0xffffu",
            "base-colour",
        ),
        ("normal_layer", "color_normal_pages", ">> 16", "normal"),
        (
            "mro_layer",
            "mro_emissive_pages",
            "& 0xffffu",
            "metallic-roughness-occlusion",
        ),
        ("emissive_layer", "mro_emissive_pages", ">> 16", "emissive"),
    ] {
        let declared = format!(
            "uint {reader}(GpuMaterial material)\n{{\n    return material.{word} {shift};\n}}"
        );
        let half = if shift == ">> 16" { "high" } else { "low" };
        assert!(
            source.contains(&declared),
            "mesh.slang does not declare `{declared}`, so its {reader} does not read the \
             {half} half of {word}; the host packs the {packed} layer there and the \
             shader would sample another page's layer number instead"
        );
    }
}

/// The neutral normal texel is **not** exactly flat, which is why
/// [`GpuMaterial::normal_texture`] is tested against
/// [`GpuMaterial::NO_PAGE`] in the shader rather than left to a neutral
/// layer on the page.
///
/// `(0.5, 0.5, 1.0)` is the neutral a normal map is authored against, and an
/// eight-bit unorm channel has no `0.5`: `128 / 255` is the nearest, and it
/// decodes through `t * 2 - 1` to a tangent-space `x` and `y` of about
/// `0.0039` rather than zero. That is a real tilt — a fifth of a degree —
/// and this engine's goldens are compared across four backends with no
/// tolerance, so a fetch that always perturbed would move every frame in the
/// tree that draws a lit surface.
///
/// The number is measured here rather than asserted to be small, so that a
/// later change to the neutral texel or to the decode reports what it did.
#[test]
fn a_neutral_normal_texel_is_not_exactly_flat() {
    // `crcbl_render::scene::PageDesc::NEUTRAL_NORMAL`, the texel a caller
    // writes when it wants a neutral normal layer *deliberately*, read back
    // the way an `Rgba8Unorm` sampler reads it.
    let neutral = [0x80u8, 0x80, 0xFF, 0xFF];
    let decoded = crate::vertex::decode_rgba8(neutral);
    let tangent_space = [
        decoded[0] * 2.0 - 1.0,
        decoded[1] * 2.0 - 1.0,
        decoded[2] * 2.0 - 1.0,
    ];
    assert_eq!(
        tangent_space[2], 1.0,
        "the blue channel's 0xFF is exactly 1"
    );
    assert_ne!(
        tangent_space[0], 0.0,
        "if this ever became exact the shader's zero-layer test could go"
    );
    // Half an eight-bit step off a half, doubled by the decode: `0x80` is
    // `128 / 255`, and `2 * (128 / 255) - 1` is `1 / 255` exactly.
    let step = 1.0 / 255.0;
    assert!(
        (tangent_space[0] - step).abs() < 1.0e-7 && tangent_space[0] == tangent_space[1],
        "the neutral texel tilts by {} on each axis, and the measured step is {step}",
        tangent_space[0]
    );
}
