//! The workgroup size, uniform block and argument layout `draw_gen.slang`
//! declares, in the layouts that shader declares.
//!
//! Same reason as [`crate::cull`]: the shader fixes a number and a byte layout,
//! every producer and every reader of those has to agree with it exactly, and
//! keeping both in the crate that owns the source means there is one place to
//! change rather than one per consumer.
//!
//! What is *not* here is **which** meshes are buckets. That is the renderer's
//! decision — [`crcbl_render::ForwardRenderer`] builds one bucket per resident
//! mesh — and this crate has no idea what is resident. Where the bucket table
//! *sits* is another matter and is here, in
//! [`pack_tables`](crate::draw_gen::pack_tables): the shader reads
//! every host-written table out of one storage buffer, so the byte layout of
//! that buffer is the shader's and belongs beside the block that carries its
//! offsets.
//!
//! An instance whose mesh names no bucket scatters nowhere and is not drawn.
//! That cannot happen while every resident mesh has a bucket, which is the
//! renderer's invariant to keep; the shader has no way to report it and does not
//! pretend to.
//!
//! The re-declared `GpuInstance` and `GpuMesh` in `draw_gen.slang` are held
//! against `mesh.slang`'s by [`crate::cull`]'s
//! `the_shared_structs_are_declared_identically_in_every_shader`, which reads
//! every source rather than a pair.
//!
//! [`crcbl_render::ForwardRenderer`]: https://docs.rs/crcbl-render

/// Invocations per workgroup, matching `[numthreads(64, 1, 1)]` on
/// the parallel entry points in `shaders/draw_gen.slang`.
///
/// One `binMain` invocation owns bucket `i` if there is one *and* routes visible
/// instance `i` if there is one, so a caller dispatches
/// `max(buckets, visible_capacity).div_ceil(WORKGROUP_SIZE)` groups of it;
/// `scatterMain` only scatters, so `visible_capacity.div_ceil(WORKGROUP_SIZE)`.
/// `startsMain` and `lateFinishMain` are one workgroup of
/// [`STARTS_WORKGROUP_SIZE`] each.
pub const WORKGROUP_SIZE: u32 = 64;

/// Invocations in `startsMain`'s one workgroup, matching that entry point's
/// `numthreads` and `STARTS_WORKGROUP_SIZE` in `shaders/draw_gen.slang`.
///
/// The prefix sum is one workgroup whatever the bucket count — each invocation
/// sums a contiguous chunk of the table and the chunk totals are scanned in
/// workgroup memory — so a caller dispatches exactly one group of it. The most
/// invocations a workgroup may have on WebGPU's default limits, which
/// `crcbl_hal::Limits::minimum` repeats and `crcbl_render::DrawGen` asserts
/// against. A power of two, which the shader's scan relies on.
pub const STARTS_WORKGROUP_SIZE: u32 = 256;

const _: () = assert!(STARTS_WORKGROUP_SIZE.is_power_of_two());

/// Bytes of the uniform block.
///
/// Eight `uint`, two `float4` — which `std140` puts at the next multiple of 16,
/// offset 32, directly behind the eighth — and six `uint` more, the last of
/// which `std140` pads out to the next multiple of 16. Checked against the
/// `Offset` decorations `slangc` emits by this module's
/// `the_draw_gen_params_block_matches_the_offsets_slangc_emits`.
pub const PARAMS_BYTES: usize = 96;

/// How many **draw regions** the per-bucket words are laid out for.
///
/// A region is one argument structure, one draw count, three dispatch-extent
/// words and one run start per bucket — a whole set of draws a pass can record.
/// Region 0 is the only one a [`DrawMode::Plain`] generator writes, and its
/// layout is the one every buffer here had before there were regions: a
/// generator that allocates one region is byte for byte what it always was.
///
/// [`EARLY_REGION`] and [`LATE_REGION`] are the camera's two occlusion phases,
/// and [`FACE_REGION_BASE`] onwards a point light's six faces. A number every
/// generator of one renderer agrees on, because the start words sit a
/// `DRAW_REGIONS * buckets` region long and a draw's constant block names one.
pub const DRAW_REGIONS: u32 = 7;

/// The region the camera's early depth prepass draws: the survivors the first
/// occlusion phase passed.
pub const EARLY_REGION: u32 = 1;

/// The region the late depth prepass draws: the survivors the second phase
/// rescued. Region 0 is the two together, which the forward pass draws.
pub const LATE_REGION: u32 = 2;

/// Point-light face `f` draws region `FACE_REGION_BASE + f`.
pub const FACE_REGION_BASE: u32 = 1;

const _: () = assert!(FACE_REGION_BASE as usize + crate::cull::FACE_COUNT <= DRAW_REGIONS as usize);
const _: () = assert!(LATE_REGION < DRAW_REGIONS);

/// Which regions a frame's survivors scatter into — `DrawGenParams::mode`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum DrawMode {
    /// Every survivor into region 0: every generator's mode before there were
    /// regions, and every cascade's and spot's still.
    #[default]
    Plain,
    /// The camera's two-phase occlusion: region 0's runs are sized for every
    /// survivor, the early scatter fills the front of each with the unmarked
    /// ones — [`EARLY_REGION`] — and the late scatter appends the rescued ones
    /// behind them — [`LATE_REGION`].
    Occlusion,
    /// A point light's culls: each survivor scatters into the region of every
    /// face its tags name, in runs packed from [`face_runs_at`].
    Faces,
}

impl DrawMode {
    /// The word `draw_gen.slang` reads.
    #[must_use]
    pub const fn word(self) -> u32 {
        match self {
            Self::Plain => 0,
            Self::Occlusion => 1,
            Self::Faces => 2,
        }
    }

    /// Regions a generator running in this mode writes.
    #[must_use]
    pub const fn regions(self) -> u32 {
        match self {
            Self::Plain => 1,
            Self::Occlusion => LATE_REGION + 1,
            Self::Faces => DRAW_REGIONS,
        }
    }
}

/// The uniform block, matching `struct DrawGenParams` in
/// `shaders/draw_gen.slang`.
///
/// `PartialEq` but not `Eq` since 2026-08: it holds the two floats
/// topic 25's uniform cut selects under.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Params {
    /// Buckets in the table, which is also how many argument structures the
    /// pass writes.
    pub bucket_count: u32,
    /// Elements `cull.slang`'s visible list holds. Its counter can exceed this;
    /// the shader clamps before it indexes anything.
    ///
    /// Also the length of the route and run regions behind the list — see
    /// [`runs_at`], which is where the layout this places is written down.
    pub visible_capacity: u32,
    /// How many groups one instance's run of the LOD hysteresis state holds —
    /// every resident mesh's group count summed, and the stride between two
    /// instances in that buffer.
    ///
    /// The same number
    /// [`ClusterDrawConstants::group_stride`](crate::meshlet::ClusterDrawConstants::group_stride)
    /// carries: this pass writes the state and the amplification stage reads it,
    /// so the two must index it identically.
    pub group_stride: u32,
    /// Where the per-bucket material modes start, in words, in the single
    /// host-written table buffer `draw_gen.slang` binds.
    ///
    /// A bucket's key is its mesh id **and** this word, which is what lets a
    /// mesh drawn by an opaque material and by a cutout one occupy two buckets —
    /// so a masked material costs a fragment stage in the depth passes for its
    /// own mesh and for no other. [`GpuMaterial::mode`](crate::mesh::GpuMaterial::mode)
    /// is the value; `crcbl_render::ForwardRenderer` is what emits one bucket
    /// per mode a scene actually holds, so an all-opaque scene's table is
    /// exactly the one it had before this region existed.
    pub bucket_modes_at: u32,
    /// Where the per-bucket cluster counts start, in words, in the same buffer.
    ///
    /// **Every host-written table shares one storage binding**, because WebGPU
    /// guarantees only eight storage buffers per shader stage and this pass
    /// bound fourteen — see `shaders/draw_gen.slang`'s header, which is where
    /// that is argued. The bucket table is at word zero and needs no offset;
    /// the offsets here say where each later region begins, and only the host
    /// knows, because each is as long as what is resident.
    ///
    /// [`pack_tables`] is what computes every one of them from the table
    /// lengths, so a caller packing the buffer and a caller filling this block
    /// cannot disagree.
    pub bucket_clusters_at: u32,
    /// Where the per-mesh [`MeshLevels`](crate::level_select::MeshLevels)
    /// records start, in words.
    pub mesh_levels_at: u32,
    /// Where the [`LevelGroup`](crate::level_select::LevelGroup) records start,
    /// in words.
    pub level_groups_at: u32,
    /// Where the level → mesh id table starts, in words.
    pub level_meshes_at: u32,
    /// The eye the uniform cut is selected from, in world space.
    ///
    /// Ordinarily the same three floats a frame writes into
    /// [`FrameUniforms::camera_position`](crate::mesh::FrameUniforms::camera_position):
    /// the two geometry paths select at different granularities and must never
    /// select from different cameras.
    ///
    /// **The two do separate on purpose in two cases, and neither is a
    /// disagreement.** A shadow cascade's frame block holds the *light*, because
    /// what that block feeds is a facing test whose viewer is the light, while
    /// detail stays denominated in the camera's pixels and keeps this field on
    /// the camera. And `crcbl_render::ForwardRenderer::set_frozen_selection_eye`
    /// pins this field alone, so a reviewer can fly away from the viewpoint a
    /// cut was chosen for and look at it — the only place a wrong cut is
    /// visible, since from the selecting eye every cut inside the budget has the
    /// same silhouette.
    pub camera_position: [f32; 3],
    /// How many pixels one unit of length subtends one unit from the eye, the
    /// pixel budget a group's projected error is compared against, and the
    /// budget an already-expanded group is held down to — topic 25's
    /// hysteresis, and [`LodBudgets`](crate::cluster_select::LodBudgets)' two
    /// halves.
    ///
    /// **This block is the only place they are uploaded.** They travelled in
    /// [`FrameUniforms`](crate::mesh::FrameUniforms) as well until topic 18's
    /// light list needed that slot; no shader had read them there since the
    /// hysteresis landed, because a group's expansion is decided once per
    /// (instance, group) here and `mesh_cluster.slang`'s amplification stage
    /// reads the answer rather than the numbers.
    pub lod_params: [f32; 3],
    /// Which regions this frame's survivors scatter into.
    pub mode: DrawMode,
    /// Regions this generator's buffers hold, and so how many copies of each
    /// bucket's static arguments the routing pass writes.
    pub draw_regions: u32,
    /// Where the face regions' runs start, in words — [`face_runs_at`]. Read
    /// only under [`DrawMode::Faces`].
    pub face_runs_at: u32,
    /// Where the `(mesh, mode) → bucket` lookup starts, in words, in the table
    /// buffer — [`TableOffsets::bucket_lookup_at`], and [`bucket_lookup`] is
    /// what it holds.
    ///
    /// The word the block's `std140` tail padding used to be, so the block is
    /// no wider for it.
    pub bucket_lookup_at: u32,
    /// How many (cluster, instance slot) pairs one task workgroup of
    /// `mesh_cluster.slang` decides: [`TASK_LANES`](crate::meshlet::TASK_LANES)
    /// where the mesh tail runs behind that amplification stage, and zero
    /// everywhere else.
    ///
    /// Non-zero, `draw_gen.slang` rewrites each bucket's mesh-dispatch extents
    /// to [`task_extents`](crate::meshlet::task_extents) once its instance
    /// count is final, so one task workgroup takes a chunk of pairs. Zero
    /// leaves `(clusters, instances, 1)`, which is what the un-amplified
    /// `meshMain` launches one workgroup per pair from — so a caller drawing
    /// without the task stage must pass zero.
    ///
    /// Non-zero also turns on the flat task dispatches: each region's
    /// [chunk starts](chunk_start_word) and one [`MeshTasksArgs`] per
    /// [flat segment](flat_segments) at [`flat_args_word`].
    pub task_lanes: u32,
    /// Where the [flat segments](flat_segments) start, in words, in the table
    /// buffer — [`TableOffsets::flat_segments_at`]. A word of the block's
    /// `std140` tail padding, so the block is no wider for it.
    pub flat_segments_at: u32,
}

impl Params {
    /// The block as the bytes a uniform buffer holds, in `std140` order.
    ///
    /// The padding is written rather than left alone, for the reason
    /// [`crate::compute_probe::Params::to_bytes`] gives: a buffer allocated for
    /// this block is [`PARAMS_BYTES`] bytes wide and a partial write leaves the
    /// rest undefined.
    #[must_use]
    pub fn to_bytes(&self) -> [u8; PARAMS_BYTES] {
        let mut bytes = [0u8; PARAMS_BYTES];
        let mut put = |at: usize, word: [u8; 4]| bytes[at..at + 4].copy_from_slice(&word);
        for (slot, value) in [
            self.bucket_count,
            self.visible_capacity,
            self.group_stride,
            self.bucket_modes_at,
            self.bucket_clusters_at,
            self.mesh_levels_at,
            self.level_groups_at,
            self.level_meshes_at,
        ]
        .into_iter()
        .enumerate()
        {
            put(slot * 4, value.to_le_bytes());
        }
        // Offset 32 is where `std140` puts the first `float4`: the eight `uint`
        // above end there, and a `float4` is 16-aligned.
        for (axis, value) in self.camera_position.into_iter().enumerate() {
            put(32 + axis * 4, value.to_le_bytes());
        }
        for (slot, value) in self.lod_params.into_iter().enumerate() {
            put(48 + slot * 4, value.to_le_bytes());
        }
        for (slot, value) in [
            self.mode.word(),
            self.draw_regions,
            self.face_runs_at,
            self.bucket_lookup_at,
            self.task_lanes,
            self.flat_segments_at,
        ]
        .into_iter()
        .enumerate()
        {
            put(64 + slot * 4, value.to_le_bytes());
        }
        bytes
    }
}

/// The single table buffer `draw_gen.slang` binds, and where each region starts.
///
/// Produced by [`pack_tables`], which is the only thing that may produce one:
/// the bytes and the four offsets have to be computed from the same lengths, and
/// a caller that packed the buffer one way and filled
/// [`Params::mesh_levels_at`] another would have a shader reading the region in
/// front of the one it meant.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Tables {
    /// The whole buffer, ready to upload. Never empty.
    pub bytes: Vec<u8>,
    /// Where each region in it starts.
    pub offsets: TableOffsets,
}

/// Where each region of [`Tables::bytes`] starts, in words.
///
/// Separate from the bytes so a caller can keep it after the upload without
/// keeping a copy of the buffer: the offsets are what every later frame's
/// [`Params`] carries, and the bytes are wanted exactly once.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TableOffsets {
    /// [`Params::bucket_modes_at`].
    pub bucket_modes_at: u32,
    /// [`Params::bucket_clusters_at`].
    pub bucket_clusters_at: u32,
    /// [`Params::mesh_levels_at`].
    pub mesh_levels_at: u32,
    /// [`Params::level_groups_at`].
    pub level_groups_at: u32,
    /// [`Params::level_meshes_at`].
    pub level_meshes_at: u32,
    /// Where the per-bucket **cluster bases** start: bucket `b`'s mesh's first
    /// cluster, one word a bucket.
    ///
    /// **Not a [`Params`] field, because `draw_gen.slang` never reads it.** It
    /// is the region `mesh_cluster.slang`'s SPIR-V stages read a cluster base
    /// out of when one multi-draw call stands for a range of buckets —
    /// [`ClusterDrawConstants::cluster_base_at`](crate::meshlet::ClusterDrawConstants::cluster_base_at)
    /// names bucket `b`'s word, and the range's later buckets are the words
    /// after it. Packed after every region `draw_gen.slang` read before it,
    /// so each of those starts where it did before this one existed.
    pub bucket_cluster_bases_at: u32,
    /// [`Params::bucket_lookup_at`]: where [`bucket_lookup`]'s words start.
    /// Packed behind the cluster bases, so no region in front of it moved when
    /// it arrived.
    pub bucket_lookup_at: u32,
    /// [`Params::flat_segments_at`]: where [`flat_segments`]' pairs start.
    /// Packed last, behind the lookup, so no region in front of it moved when
    /// it arrived.
    pub flat_segments_at: u32,
}

/// Packs every host-written table `draw_gen.slang` reads into one buffer.
///
/// The regions are laid out in the order that shader's `tables` binding
/// documents: the bucket table at word zero, then the per-bucket material modes,
/// then the per-bucket cluster counts, then the per-mesh
/// [`MeshLevels`](crate::level_select::MeshLevels) records, then the
/// [`LevelGroup`](crate::level_select::LevelGroup) records, then the level →
/// mesh id table. Then one region that shader does not read: the per-bucket
/// cluster bases, for [`TableOffsets::bucket_cluster_bases_at`]'s reader. Then
/// the `(mesh, mode) → bucket` lookup [`bucket_lookup`] builds from the bucket
/// table and its modes, which is how that shader routes a survivor. **One buffer because a WebGPU device guarantees only eight
/// storage buffers per shader stage** and the pass bound fourteen; the tables
/// were chosen for the merge because they are written together, when a mesh
/// becomes resident, and never per frame.
///
/// **Each of the three selection regions is padded to at least one record**, so
/// a renderer whose meshes have no hierarchy at all — the ordinary case — still
/// has a word for every index the shader can form. A zero-length region would
/// otherwise put `level_meshes_at` at the end of the buffer, and every mesh's
/// `first_level` names element zero of that region whether it has a DAG or not.
///
/// # Errors
///
/// `None` if the packed buffer is longer than a `u32` of words can address,
/// which is a table built far past anything a device would allocate rather than
/// a runtime condition — and so is a bucket lookup [`bucket_lookup`] refuses.
#[must_use]
pub fn pack_tables(
    bucket_meshes: &[u32],
    bucket_modes: &[u32],
    bucket_clusters: &[u32],
    bucket_cluster_bases: &[u32],
    mesh_levels: &[crate::level_select::MeshLevels],
    level_groups: &[crate::level_select::LevelGroup],
    level_meshes: &[u32],
) -> Option<Tables> {
    let mut bytes: Vec<u8> = Vec::new();
    let offset = |bytes: &[u8]| u32::try_from(bytes.len() / 4).ok();

    let words = |values: &[u32]| -> Vec<u8> {
        values
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect()
    };
    // At least one record, for the reason the docs give.
    let padded = |mut region: Vec<u8>, stride: usize| -> Vec<u8> {
        if region.is_empty() {
            region = vec![0u8; stride];
        }
        region
    };

    bytes.extend_from_slice(&words(bucket_meshes));
    let bucket_modes_at = offset(&bytes)?;
    bytes.extend_from_slice(&words(bucket_modes));
    let bucket_clusters_at = offset(&bytes)?;
    bytes.extend_from_slice(&words(bucket_clusters));
    let mesh_levels_at = offset(&bytes)?;
    bytes.extend_from_slice(&padded(
        crate::level_select::mesh_levels_bytes(mesh_levels),
        crate::level_select::MESH_LEVELS_STRIDE,
    ));
    let level_groups_at = offset(&bytes)?;
    bytes.extend_from_slice(&padded(
        crate::level_select::level_group_bytes(level_groups),
        crate::level_select::LEVEL_GROUP_STRIDE,
    ));
    let level_meshes_at = offset(&bytes)?;
    bytes.extend_from_slice(&padded(words(level_meshes), 4));
    let bucket_cluster_bases_at = offset(&bytes)?;
    bytes.extend_from_slice(&words(bucket_cluster_bases));
    let bucket_lookup_at = offset(&bytes)?;
    bytes.extend_from_slice(&words(&bucket_lookup(bucket_meshes, bucket_modes)?));
    let flat_segments_at = offset(&bytes)?;
    let segments: Vec<u32> = flat_segments(bucket_modes)
        .into_iter()
        .flat_map(|(first, end)| [first, end])
        .collect();
    bytes.extend_from_slice(&words(&segments));
    // The whole buffer is bound as a descriptor, and a zero-length one is not a
    // descriptor any backend takes. The padding above guarantees it, and this is
    // what says so where a reader meets it.
    debug_assert!(!bytes.is_empty());

    Some(Tables {
        bytes,
        offsets: TableOffsets {
            bucket_modes_at,
            bucket_clusters_at,
            mesh_levels_at,
            level_groups_at,
            level_meshes_at,
            bucket_cluster_bases_at,
            bucket_lookup_at,
            flat_segments_at,
        },
    })
}

/// How many pipeline partitions a pass can split the bucket table into — one
/// per material mode for the depth passes' four pipelines, one per side for
/// the colour pass's two — and so how many flat task dispatches each draw
/// region has, matching `FLAT_SEGMENTS` in `draw_gen.slang`. [`flat_segment`]
/// numbers them.
pub const FLAT_SEGMENTS: u32 = 6;

/// The flat segment a partition of the bucket table draws through: the buckets
/// whose `mode & key` is `value`, where `key` is the material-mode bits the
/// pass splits by. Every mode bit — the depth passes, a pipeline per mode — is
/// segments 0 to 3, one per mode; the double-sided bit alone — the colour pass,
/// a pipeline per side — is segments 4 and 5. `None` for any other split,
/// which no pass records.
#[must_use]
pub const fn flat_segment(key: u32, value: u32) -> Option<u32> {
    use crate::mesh::GpuMaterial;
    if key == GpuMaterial::MODE_MASK && value <= GpuMaterial::MODE_MASK {
        Some(value)
    } else if key == GpuMaterial::DOUBLE_SIDED && value & !GpuMaterial::DOUBLE_SIDED == 0 {
        Some(GpuMaterial::MODE_MASK + 1 + value / GpuMaterial::DOUBLE_SIDED)
    } else {
        None
    }
}

/// Each [flat segment](flat_segment)'s run of buckets, `(first, end)`, as
/// [`pack_tables`] lays them down for `draw_gen.slang`'s flat dispatches.
///
/// **A run, or nothing**: a segment whose buckets are not one contiguous run
/// — a table not numbered mode-major — or that has none is `(0, 0)`, which the
/// shader dispatches no workgroups for. One flat call can only stand for
/// consecutive buckets, so a renderer drawing through these must build its
/// table mode-major, and must check the partition it records is the run
/// recorded here.
#[must_use]
pub fn flat_segments(bucket_modes: &[u32]) -> [(u32, u32); FLAT_SEGMENTS as usize] {
    use crate::mesh::GpuMaterial;
    let mut segments = [(0, 0); FLAT_SEGMENTS as usize];
    for (key, values) in [
        (GpuMaterial::MODE_MASK, 0..=GpuMaterial::MODE_MASK),
        (GpuMaterial::DOUBLE_SIDED, 0..=GpuMaterial::DOUBLE_SIDED),
    ] {
        for value in values {
            let Some(segment) = flat_segment(key, value) else {
                continue;
            };
            let buckets: Vec<u32> = (0u32..)
                .zip(bucket_modes)
                .filter(|(_, mode)| **mode & key == value)
                .map(|(bucket, _)| bucket)
                .collect();
            if let (Some(&first), Some(&last)) = (buckets.first(), buckets.last())
                && usize::try_from(last - first + 1).ok() == Some(buckets.len())
            {
                segments[segment as usize] = (first, last + 1);
            }
        }
    }
    segments
}

/// How many material modes a bucket key can hold: every value
/// [`GpuInstance::MATERIAL_MODE_MASK`](crate::mesh::GpuInstance::MATERIAL_MODE_MASK)
/// can carry, matching `MATERIAL_MODES` in `draw_gen.slang`. The row width of
/// [`bucket_lookup`].
pub const MATERIAL_MODES: u32 = (crate::mesh::GpuInstance::MATERIAL_MODE_MASK
    >> crate::mesh::GpuInstance::MATERIAL_MODE_SHIFT)
    + 1;

/// The `(mesh, mode) → bucket` lookup `draw_gen.slang`'s `binMain` routes a
/// survivor through, as the words [`pack_tables`] lays down at
/// [`TableOffsets::bucket_lookup_at`].
///
/// Word 0 is the number of mesh rows, one past the largest mesh id any bucket
/// draws; row `m` is the [`MATERIAL_MODES`] words after `1 + m *
/// MATERIAL_MODES`, and word `mode` of it is the bucket drawing mesh `m` in
/// that mode, or [`NO_BUCKET`] where none does. A survivor's level mesh at or
/// past the row count has no bucket, and the shader answers [`NO_BUCKET`]
/// without reading a row.
///
/// **The same answer the linear walk of the bucket table gave, for every
/// key**, which is what makes this a pure speed change: that walk took the
/// *first* bucket matching both halves, so a key two buckets share keeps the
/// earlier, and a bucket whose mode no instance can carry — one at or past
/// [`MATERIAL_MODES`] — was never matched and is left out. The renderer builds
/// no such table; the rule is kept anyway so no input can tell the two apart.
///
/// Sized by the largest mesh id, not by the bucket count, so a caller naming
/// ids far past its mesh table pays for the rows in between — a bucket's mesh
/// id indexes the mesh table, so no table the renderer builds does.
///
/// # Errors
///
/// `None` if the lookup would be longer than a `u32` of words can address, or
/// if the two tables differ in length.
#[must_use]
pub fn bucket_lookup(bucket_meshes: &[u32], bucket_modes: &[u32]) -> Option<Vec<u32>> {
    if bucket_meshes.len() != bucket_modes.len() {
        return None;
    }
    let largest = bucket_meshes
        .iter()
        .zip(bucket_modes)
        .filter(|(_, mode)| **mode < MATERIAL_MODES)
        .map(|(mesh, _)| *mesh)
        .max();
    let rows = match largest {
        Some(largest) => largest.checked_add(1)?,
        None => 0,
    };
    let entries = rows.checked_mul(MATERIAL_MODES)?.checked_add(1)?;
    let mut lookup = vec![NO_BUCKET; usize::try_from(entries).ok()?];
    lookup[0] = rows;
    for (bucket, (mesh, mode)) in bucket_meshes.iter().zip(bucket_modes).enumerate() {
        if *mode >= MATERIAL_MODES {
            continue;
        }
        let slot = &mut lookup[1 + (*mesh * MATERIAL_MODES + *mode) as usize];
        if *slot == NO_BUCKET {
            *slot = u32::try_from(bucket).ok()?;
        }
    }
    Some(lookup)
}

/// What `draw_gen.slang` writes as a survivor's route when no bucket matches its
/// mesh and its material mode, matching `NO_BUCKET` there. `scatterMain` sends
/// such a survivor nowhere.
pub const NO_BUCKET: u32 = u32::MAX;

/// The first word of the run region in the buffer `draw_gen.slang` binds as
/// `visible_instances` — where the first bucket's run starts in every frame.
///
/// That buffer is six regions, with `C` for `visible_capacity` and `B` for the
/// bucket count, and this module's functions are where each begins:
///
/// | region | words |
/// |---|---|
/// | `cull.slang`'s survivor list | `0..C` |
/// | each survivor's route — its bucket, or [`NO_BUCKET`] | `C..runs_at(C)` |
/// | every bucket's run, end to end | `runs_at(C)..run_start_word(C, B, 0, 0)` |
/// | each region's bucket run starts this frame | `run_start_word(C, B, 0, 0)..bucket_mesh_word(C, B, 0)` |
/// | each bucket's mesh | `bucket_mesh_word(C, B, 0)..face_runs_at(C, B)` |
/// | a point light's face runs, where built | `face_runs_at(C, B)..runs_words(C, B, true)` |
///
/// **The runs share one region of `C` words**, because a survivor lands in one
/// bucket and the runs between them hold what the list does. A run's start is
/// therefore a per-frame number — the survivors in every earlier bucket — which
/// `draw_gen.slang`'s `startsMain` writes, and which a geometry stage reads out
/// of the word [`run_start_word`] names. See that shader's header.
#[must_use]
pub const fn runs_at(visible_capacity: u32) -> u32 {
    2 * visible_capacity
}

/// Which word of the same buffer holds where bucket `bucket`'s run of region
/// `region` starts this frame, as an absolute word index into that buffer — the
/// word [`DrawConstants::start_at`](crate::mesh::DrawConstants::start_at) names.
///
/// The starts sit behind the runs, [`DRAW_REGIONS`] regions of them a bucket
/// count apart, so region 0's are at the words they always were. See
/// [`runs_at`] for the layout.
#[must_use]
pub const fn run_start_word(
    visible_capacity: u32,
    bucket_count: u32,
    region: u32,
    bucket: u32,
) -> u32 {
    3 * visible_capacity + region * bucket_count + bucket
}

/// Which word of the same buffer holds bucket `bucket`'s mesh — the word
/// [`DrawConstants::mesh_at`](crate::mesh::DrawConstants::mesh_at) names.
///
/// Behind every region's starts, one word a bucket, so consecutive buckets'
/// meshes are consecutive words as their starts are: that is what lets one
/// multi-draw call stand for a range of buckets, each draw reading the words
/// its draw index past the first bucket's. `draw_gen.slang`'s `binMain` writes
/// them every frame from the bucket table. See [`runs_at`] for the layout.
#[must_use]
pub const fn bucket_mesh_word(visible_capacity: u32, bucket_count: u32, bucket: u32) -> u32 {
    run_start_word(visible_capacity, bucket_count, DRAW_REGIONS, bucket)
}

/// Which word of the same buffer holds where bucket `bucket`'s task chunks
/// start in region `region` this frame — the word
/// [`ClusterDrawConstants::chunk_starts_at`](crate::meshlet::ClusterDrawConstants::chunk_starts_at)
/// names, behind every bucket's mesh.
///
/// `bucket_count + 1` words a region, so `bucket` may be `bucket_count`: that
/// word holds where the region's chunks end, and a flat segment's chunk count
/// is the difference of its two ends'. `draw_gen.slang`'s `startsMain` and
/// `lateFinishMain` write them as one running sum per scan, where
/// [`Params::task_lanes`] is non-zero — so only a difference within one region
/// is a count. [`meshlet::chunk_starts`](crate::meshlet::chunk_starts) is the
/// host twin of what a region holds.
#[must_use]
pub const fn chunk_start_word(
    visible_capacity: u32,
    bucket_count: u32,
    region: u32,
    bucket: u32,
) -> u32 {
    bucket_mesh_word(visible_capacity, bucket_count, bucket_count)
        + region * (bucket_count + 1)
        + bucket
}

/// Where a point-light generator's face runs start: behind every region's
/// starts, the buckets' meshes and every region's chunk starts.
#[must_use]
pub const fn face_runs_at(visible_capacity: u32, bucket_count: u32) -> u32 {
    chunk_start_word(visible_capacity, bucket_count, DRAW_REGIONS, 0)
}

/// Which word of the counts-and-extents buffer holds word `slot` of flat
/// segment `segment`'s task dispatch in region `region`, in a generator that
/// allocates `draw_regions` regions: behind all of them, [`FLAT_SEGMENTS`]
/// [`MeshTasksArgs`] a region. The same arithmetic as `draw_gen.slang`'s
/// `flat_arg_word`.
#[must_use]
pub const fn flat_args_word(
    bucket_count: u32,
    draw_regions: u32,
    region: u32,
    segment: u32,
    slot: u32,
) -> u32 {
    draw_regions * 4 * bucket_count
        + (region * FLAT_SEGMENTS + segment) * MESH_ARGS_WORDS as u32
        + slot
}

/// Words the whole buffer holds: the regions [`runs_at`] lays out, and so **one
/// capacity of runs however many buckets there are**, plus [`DRAW_REGIONS`]
/// words of start and one of mesh per bucket.
///
/// `faces` adds a point light's face runs behind the starts: six capacities —
/// a survivor can reach every face — and one word more, so a face whose runs
/// are empty and start at the very end still names a word inside the buffer,
/// which `mesh_cluster.slang`'s task stage reads even for a bucket it then
/// dispatches nothing of.
///
/// `None` if that is more words than a `u32` addresses, which is what the shader
/// indexes the buffer with.
#[must_use]
pub fn runs_words(visible_capacity: u32, bucket_count: u32, faces: bool) -> Option<u32> {
    let starts = visible_capacity
        .checked_mul(3)?
        .checked_add(bucket_count.checked_mul(DRAW_REGIONS + 1)?)?
        .checked_add(bucket_count.checked_add(1)?.checked_mul(DRAW_REGIONS)?)?;
    if faces {
        let face_runs = u32::try_from(crate::cull::FACE_COUNT)
            .ok()?
            .checked_mul(visible_capacity)?
            .checked_add(1)?;
        starts.checked_add(face_runs)
    } else {
        Some(starts)
    }
}

/// Words in one indexed-indirect argument structure.
pub const DRAW_ARGS_WORDS: usize = 5;

/// Bytes of one indexed-indirect argument structure, which is the `stride` a
/// [`DrawIndirect`] or [`DrawIndirectCount`] over this buffer carries.
///
/// [`DrawIndirect`]: https://docs.rs/crcbl-hal
/// [`DrawIndirectCount`]: https://docs.rs/crcbl-hal
pub const DRAW_INDEXED_ARGS_BYTES: usize = DRAW_ARGS_WORDS * 4;

/// One indexed indirect draw's arguments, matching what `draw_gen.slang` writes.
///
/// **The layout is not this engine's to choose.** It is
/// `VkDrawIndexedIndirectCommand`, and `D3D12_DRAW_INDEXED_ARGUMENTS` and
/// `wgpu`'s `DrawIndexedIndirectArgs` are the same five words in the same order
/// — a driver reads these bytes directly, so the only correct layout is the
/// one every API already agreed on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DrawIndexedArgs {
    /// Indices this draw reads, starting at [`first_index`](Self::first_index).
    pub index_count: u32,
    /// Instances of it to draw. Written by the GPU: this is the word
    /// `draw_gen.slang`'s `scatterMain` increments as it scatters, so it is both
    /// the count and the pass's slot allocator.
    pub instance_count: u32,
    /// First index, in the shared index pool.
    pub first_index: u32,
    /// Added to every index before it selects a vertex. **Signed**, and always
    /// zero here — the mesh's base vertex reaches the shader through the mesh
    /// table instead, because the four shader targets disagree about what a
    /// draw's base vertex does to `SV_VertexID`. See `mesh.slang`'s header.
    pub vertex_offset: i32,
    /// The draw's first instance. Always zero here, for the same disagreement's
    /// sake: `SV_InstanceID` counts from zero on every target only while this
    /// is zero.
    pub first_instance: u32,
}

impl DrawIndexedArgs {
    /// The arguments as the bytes an indirect buffer holds.
    #[must_use]
    pub fn to_bytes(&self) -> [u8; DRAW_INDEXED_ARGS_BYTES] {
        let mut bytes = [0u8; DRAW_INDEXED_ARGS_BYTES];
        for (slot, value) in [
            self.index_count,
            self.instance_count,
            self.first_index,
            #[allow(clippy::cast_sign_loss)]
            {
                self.vertex_offset as u32
            },
            self.first_instance,
        ]
        .into_iter()
        .enumerate()
        {
            let at = slot * 4;
            bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
        }
        bytes
    }

    /// The arguments decoded from the bytes an indirect buffer holds — the
    /// shape a readback compares against the draws a CPU would have recorded.
    #[must_use]
    pub fn from_bytes(bytes: &[u8; DRAW_INDEXED_ARGS_BYTES]) -> Self {
        let word = |slot: usize| {
            u32::from_le_bytes(
                bytes[slot * 4..slot * 4 + 4]
                    .try_into()
                    .unwrap_or_else(|_| unreachable!("a four-byte window of a fixed-size array")),
            )
        };
        Self {
            index_count: word(0),
            instance_count: word(1),
            first_index: word(2),
            #[allow(clippy::cast_possible_wrap)]
            vertex_offset: word(3) as i32,
            first_instance: word(4),
        }
    }
}

/// Words in one mesh-dispatch argument structure.
pub const MESH_ARGS_WORDS: usize = 3;

/// Bytes of one mesh-dispatch argument structure, which is the `stride` a
/// [`DrawIndirect`] over this buffer carries.
///
/// [`DrawIndirect`]: https://docs.rs/crcbl-hal
pub const MESH_ARGS_BYTES: usize = MESH_ARGS_WORDS * 4;

/// One mesh-shading dispatch's workgroup counts, matching what `draw_gen.slang`
/// writes and what `CommandEncoder::draw_mesh_tasks_indirect` reads.
///
/// **The layout is not this engine's to choose**, for
/// [`DrawIndexedArgs`]' reason: it is `VkDrawMeshTasksIndirectCommandEXT`, and
/// `D3D12_DISPATCH_MESH_ARGUMENTS` and Metal's
/// `MTLDispatchThreadgroupsIndirectArguments` are the same three words in the
/// same order.
///
/// [`group_count_y`](Self::group_count_y) is the one the GPU decides: it is how
/// many instances survived culling into this bucket, so a dispatch reading it
/// launches no workgroups for the ones that did not. The other two are the
/// bucket's mesh's cluster count and one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MeshTasksArgs {
    /// Workgroups on x: clusters in the bucket's mesh, one workgroup each.
    pub group_count_x: u32,
    /// Workgroups on y: **surviving** instances in the bucket's run, which is
    /// the same number `DrawIndexedArgs::instance_count` carries and the whole
    /// reason this structure is read from memory rather than passed.
    pub group_count_y: u32,
    /// Workgroups on z, which is one: a (cluster, instance) pair is two
    /// dimensions and the third is what the APIs' structures all have.
    pub group_count_z: u32,
}

impl MeshTasksArgs {
    /// The arguments as the bytes an indirect buffer holds.
    #[must_use]
    pub fn to_bytes(&self) -> [u8; MESH_ARGS_BYTES] {
        let mut bytes = [0u8; MESH_ARGS_BYTES];
        for (slot, value) in [self.group_count_x, self.group_count_y, self.group_count_z]
            .into_iter()
            .enumerate()
        {
            let at = slot * 4;
            bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
        }
        bytes
    }

    /// The arguments decoded from the bytes an indirect buffer holds — the
    /// shape a readback compares against the dispatch a CPU would have sized.
    #[must_use]
    pub fn from_bytes(bytes: &[u8; MESH_ARGS_BYTES]) -> Self {
        let word = |slot: usize| {
            u32::from_le_bytes(
                bytes[slot * 4..slot * 4 + 4]
                    .try_into()
                    .unwrap_or_else(|_| unreachable!("a four-byte window of a fixed-size array")),
            )
        };
        Self {
            group_count_x: word(0),
            group_count_y: word(1),
            group_count_z: word(2),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The constant and the shader must name the same workgroup size, for the
    /// reason [`crate::cull`]'s twin gives: a mismatch shows up only as a partly
    /// generated draw list, which reads as "those instances were culled".
    #[test]
    fn the_workgroup_size_matches_the_numthreads_draw_gen_slang_declares() {
        let source = include_str!("../shaders/draw_gen.slang");
        for entry in ["binMain", "scatterMain", "lateScatterMain"] {
            let declaration = format!(
                "[numthreads({WORKGROUP_SIZE}, 1, 1)]\nvoid {entry}(uint3 thread: SV_DispatchThreadID)"
            );
            assert!(
                source.contains(&declaration),
                "draw_gen.slang does not declare `{declaration}`; WORKGROUP_SIZE has drifted from \
                 the shader"
            );
        }
        for entry in ["startsMain", "lateFinishMain"] {
            let declaration = format!(
                "[numthreads({STARTS_WORKGROUP_SIZE}, 1, 1)]\nvoid {entry}(uint3 thread: SV_GroupThreadID)"
            );
            assert!(
                source.contains(&declaration),
                "draw_gen.slang does not declare `{declaration}`; STARTS_WORKGROUP_SIZE has \
                 drifted from the shader"
            );
        }
        let scan = format!("static const uint STARTS_WORKGROUP_SIZE = {STARTS_WORKGROUP_SIZE};");
        assert!(
            source.contains(&scan),
            "draw_gen.slang does not declare `{scan}`, which sizes its chunks and its scan"
        );
    }

    /// The offsets `slangc` actually emitted for `DrawGenParams`, read out of
    /// the disassembly.
    #[test]
    fn the_draw_gen_params_block_matches_the_offsets_slangc_emits() {
        // `OpMemberDecorate %DrawGenParams_std140 n Offset …`: 0, 4, 8, 12, 16,
        // 20, 24, 28, 32, 48, 64, 68, 72, 76, 80, 84.
        assert_eq!(PARAMS_BYTES, 96);
        assert_eq!(
            PARAMS_BYTES % 16,
            0,
            "std140 rounds a uniform block's size up to a multiple of 16, so a block that is not \
             one already is a block the shader and the CPU disagree about the width of"
        );
        let bytes = Params {
            bucket_count: 2,
            visible_capacity: 9,
            group_stride: 11,
            bucket_modes_at: 12,
            bucket_clusters_at: 13,
            mesh_levels_at: 17,
            level_groups_at: 19,
            level_meshes_at: 23,
            camera_position: [1.5, 2.5, 3.5],
            lod_params: [4.5, 5.5, 6.5],
            mode: DrawMode::Faces,
            draw_regions: DRAW_REGIONS,
            face_runs_at: 29,
            bucket_lookup_at: 31,
            task_lanes: 37,
            flat_segments_at: 41,
        }
        .to_bytes();
        let uint_at =
            |offset: usize| u32::from_le_bytes(bytes[offset..offset + 4].try_into().expect("4"));
        let float_at =
            |offset: usize| f32::from_le_bytes(bytes[offset..offset + 4].try_into().expect("4"));
        assert_eq!(uint_at(0), 2, "bucket_count at offset 0");
        assert_eq!(uint_at(4), 9, "visible_capacity at offset 4");
        assert_eq!(uint_at(8), 11, "group_stride at offset 8");
        assert_eq!(uint_at(12), 12, "bucket_modes_at at offset 12");
        assert_eq!(uint_at(16), 13, "bucket_clusters_at at offset 16");
        assert_eq!(uint_at(20), 17, "mesh_levels_at at offset 20");
        assert_eq!(uint_at(24), 19, "level_groups_at at offset 24");
        assert_eq!(uint_at(28), 23, "level_meshes_at at offset 28");
        assert_eq!(float_at(32), 1.5, "camera_position at offset 32");
        assert_eq!(float_at(40), 3.5, "and it is three floats wide");
        assert_eq!(uint_at(44), 0, "the fourth component is padding, and zero");
        assert_eq!(float_at(48), 4.5, "lod_params at offset 48");
        assert_eq!(float_at(52), 5.5, "and its expand budget beside it");
        assert_eq!(float_at(56), 6.5, "and the hold budget after that");
        assert_eq!(uint_at(60), 0, "the fourth component is padding, and zero");
        assert_eq!(uint_at(64), 2, "mode at offset 64");
        assert_eq!(uint_at(68), DRAW_REGIONS, "draw_regions at offset 68");
        assert_eq!(uint_at(72), 29, "face_runs_at at offset 72");
        assert_eq!(uint_at(76), 31, "bucket_lookup_at at offset 76");
        assert_eq!(uint_at(80), 37, "task_lanes at offset 80");
        assert_eq!(uint_at(84), 41, "flat_segments_at at offset 84");
        assert!(
            bytes[88..].iter().all(|byte| *byte == 0),
            "the std140 tail behind it is padding, and zero"
        );
        assert_eq!(bytes.len(), 96, "and the block ends there");
    }

    /// The regions [`pack_tables`] lays out are the ones the offsets it returns
    /// name, and every one of them decodes back to what went in.
    ///
    /// Both halves matter and neither implies the other: a packer whose offsets
    /// were all zero would still round-trip the first region, and one that got
    /// the offsets right while writing a region at the wrong stride would still
    /// place them.
    #[test]
    fn the_packed_tables_decode_at_the_offsets_they_report() {
        use crate::cluster_dag::GroupBounds;
        use crate::cluster_select::GroupCost;
        use crate::level_select::{LEVEL_GROUP_STRIDE, LevelGroup, MESH_LEVELS_STRIDE, MeshLevels};

        let bucket_meshes = [7u32, 8, 9];
        // Two modes over three buckets, so a packer that wrote the mesh ids into
        // this region — or read it at the bucket table's offset — is a different
        // set of words rather than the same ones.
        let bucket_modes = [0u32, 1, 0];
        let bucket_clusters = [70u32, 80, 90];
        let bucket_cluster_bases = [700u32, 800, 900];
        let mesh_levels = [
            MeshLevels {
                first_group: 0,
                group_count: 2,
                first_level: 0,
                top_level: 1,
            },
            MeshLevels {
                first_group: 2,
                group_count: 0,
                first_level: 2,
                top_level: 0,
            },
        ];
        let group = |level: u32, error: f32| LevelGroup {
            level,
            cost: GroupCost {
                error,
                bounds: GroupBounds {
                    center: [1.0, 2.0, 3.0],
                    radius: 4.0,
                },
            },
        };
        let level_groups = [group(0, 0.25), group(1, 0.5)];
        let level_meshes = [11u32, 12, 13];

        let packed = pack_tables(
            &bucket_meshes,
            &bucket_modes,
            &bucket_clusters,
            &bucket_cluster_bases,
            &mesh_levels,
            &level_groups,
            &level_meshes,
        )
        .expect("a table this small addresses");
        let word_at = |word: u32| {
            let at = word as usize * 4;
            u32::from_le_bytes(packed.bytes[at..at + 4].try_into().expect("4"))
        };

        for (bucket, mesh) in bucket_meshes.iter().enumerate() {
            let bucket = u32::try_from(bucket).expect("small");
            assert_eq!(word_at(bucket), *mesh, "bucket table at word 0");
            assert_eq!(
                word_at(packed.offsets.bucket_modes_at + bucket),
                bucket_modes[bucket as usize],
                "material modes at bucket_modes_at"
            );
            assert_eq!(
                word_at(packed.offsets.bucket_clusters_at + bucket),
                bucket_clusters[bucket as usize],
                "cluster counts at bucket_clusters_at"
            );
            assert_eq!(
                word_at(packed.offsets.bucket_cluster_bases_at + bucket),
                bucket_cluster_bases[bucket as usize],
                "cluster bases at bucket_cluster_bases_at"
            );
        }
        for (index, record) in mesh_levels.iter().enumerate() {
            let at = packed.offsets.mesh_levels_at
                + u32::try_from(index * MESH_LEVELS_STRIDE / 4).expect("small");
            assert_eq!(word_at(at), record.first_group);
            assert_eq!(word_at(at + 1), record.group_count);
            assert_eq!(word_at(at + 2), record.first_level);
            assert_eq!(word_at(at + 3), record.top_level);
        }
        for (index, record) in level_groups.iter().enumerate() {
            let at = packed.offsets.level_groups_at
                + u32::try_from(index * LEVEL_GROUP_STRIDE / 4).expect("small");
            let start = at as usize * 4;
            assert_eq!(
                LevelGroup::from_bytes(
                    packed.bytes[start..start + LEVEL_GROUP_STRIDE]
                        .try_into()
                        .expect("one whole record")
                ),
                *record
            );
        }
        for (index, mesh) in level_meshes.iter().enumerate() {
            let at = packed.offsets.level_meshes_at + u32::try_from(index).expect("small");
            assert_eq!(word_at(at), *mesh, "level table at level_meshes_at");
        }
        assert_eq!(
            packed.offsets.bucket_lookup_at,
            packed.offsets.bucket_cluster_bases_at + 3,
            "the lookup directly behind the cluster bases"
        );
        let lookup = bucket_lookup(&bucket_meshes, &bucket_modes).expect("a small lookup");
        for (index, expected) in lookup.iter().enumerate() {
            let at = packed.offsets.bucket_lookup_at + u32::try_from(index).expect("small");
            assert_eq!(
                word_at(at),
                *expected,
                "lookup word {index} at bucket_lookup_at"
            );
        }
        assert_eq!(
            packed.offsets.flat_segments_at as usize,
            packed.offsets.bucket_lookup_at as usize + lookup.len(),
            "the flat segments directly behind the lookup"
        );
        // Modes 0, 1, 0: mode 1 is one run and mode 0 is not, and neither
        // side is either — so every segment but the masked one is empty.
        let segments: Vec<u32> = (0..FLAT_SEGMENTS * 2)
            .map(|index| word_at(packed.offsets.flat_segments_at + index))
            .collect();
        assert_eq!(segments, [0, 0, 1, 2, 0, 0, 0, 0, 0, 3, 0, 0]);
        assert_eq!(
            packed.bytes.len(),
            (packed.offsets.flat_segments_at + FLAT_SEGMENTS * 2) as usize * 4,
            "the flat segments last, and the buffer's last words"
        );
    }

    /// **Each flat segment is its partition's one run of buckets, or empty**:
    /// the four modes for the depth split and the two sides for the colour
    /// split, over a mode-major table and tables that are not.
    #[test]
    fn a_flat_segment_is_its_partition_s_run() {
        use crate::mesh::GpuMaterial;
        let masked = GpuMaterial::ALPHA_MODE_MASK;
        let double = GpuMaterial::DOUBLE_SIDED;
        let both = GpuMaterial::MODE_MASK;
        for (value, segment) in [(0, 0), (masked, 1), (double, 2), (both, 3)] {
            assert_eq!(flat_segment(GpuMaterial::MODE_MASK, value), Some(segment));
        }
        assert_eq!(flat_segment(double, 0), Some(4));
        assert_eq!(flat_segment(double, double), Some(5));
        assert_eq!(
            flat_segment(double, masked),
            None,
            "a value outside the key"
        );
        assert_eq!(flat_segment(masked, 0), None, "a split no pass makes");
        assert_eq!(flat_segment(GpuMaterial::MODE_MASK, both + 1), None);
        assert_eq!(FLAT_SEGMENTS, 6);

        // Mode-major, every mode held.
        assert_eq!(
            flat_segments(&[0, 0, masked, double, double, both]),
            [(0, 2), (2, 3), (3, 5), (5, 6), (0, 3), (3, 6)]
        );
        // Two modes of one side: the side is both of them.
        assert_eq!(
            flat_segments(&[double, double, both]),
            [(0, 0), (0, 0), (0, 2), (2, 3), (0, 0), (0, 3)]
        );
        // One mode: the whole table is its segment and its side's.
        assert_eq!(
            flat_segments(&[0; 4]),
            [(0, 4), (0, 0), (0, 0), (0, 0), (0, 4), (0, 0)]
        );
        // Mesh-major: no mode is one run, so only what happens to be one is
        // laid down, and a renderer drawing flat calls refuses the rest.
        assert_eq!(
            flat_segments(&[0, masked, 0, masked]),
            [(0, 0), (0, 0), (0, 0), (0, 0), (0, 4), (0, 0)]
        );
        assert_eq!(flat_segments(&[]), [(0, 0); FLAT_SEGMENTS as usize]);
    }

    /// The walk `binMain` did before the lookup, transcribed: the first bucket
    /// whose mesh and mode both match, or [`NO_BUCKET`].
    fn linear_route(bucket_meshes: &[u32], bucket_modes: &[u32], mesh: u32, mode: u32) -> u32 {
        bucket_meshes
            .iter()
            .zip(bucket_modes)
            .position(|(bucket_mesh, bucket_mode)| *bucket_mesh == mesh && *bucket_mode == mode)
            .map_or(NO_BUCKET, |bucket| u32::try_from(bucket).expect("small"))
    }

    /// `draw_gen.slang`'s `bucket_for`, transcribed: the row count, then a row.
    fn looked_up(lookup: &[u32], mesh: u32, mode: u32) -> u32 {
        if mesh >= lookup[0] {
            return NO_BUCKET;
        }
        lookup[1 + (mesh * MATERIAL_MODES + mode) as usize]
    }

    /// **The lookup answers every key as the linear walk did**, over tables
    /// shaped like the renderer's and tables it never builds.
    ///
    /// Every mode an instance can carry and every mesh id up to past the
    /// largest, on: no buckets; one; the renderer's shape, a mesh's levels once
    /// per mode with a mesh id the table skips; a key two buckets share, where
    /// the walk kept the earlier; a mode no instance can carry; and the
    /// measured scene's 938 buckets over scattered ids.
    #[test]
    fn the_bucket_lookup_routes_every_key_as_the_linear_walk_did() {
        let mut scattered_meshes = Vec::new();
        let mut scattered_modes = Vec::new();
        for bucket in 0..938u32 {
            // Mesh ids that repeat and skip, and a mode cycling through all
            // four, so keys are shared and ids are missing.
            scattered_meshes.push((bucket * 7 / 3) % 1_500);
            scattered_modes.push((bucket / 5) % MATERIAL_MODES);
        }
        let tables: [(&str, Vec<u32>, Vec<u32>); 6] = [
            ("no buckets", vec![], vec![]),
            ("one bucket", vec![4], vec![0]),
            (
                "levels once per mode",
                vec![0, 5, 6, 2, 0, 5, 6, 2],
                vec![0, 0, 0, 0, 1, 1, 1, 1],
            ),
            ("a shared key", vec![3, 1, 3, 3], vec![2, 2, 2, 0]),
            (
                "a mode past the mask",
                vec![9, 2, 9],
                vec![MATERIAL_MODES, 1, 3],
            ),
            ("the measured scene", scattered_meshes, scattered_modes),
        ];
        for (name, meshes, modes) in &tables {
            let lookup = bucket_lookup(meshes, modes).expect("a small lookup");
            let largest = meshes.iter().copied().max().unwrap_or(0);
            let mut routed = 0;
            for mesh in 0..largest + 3 {
                for mode in 0..MATERIAL_MODES {
                    let expected = linear_route(meshes, modes, mesh, mode);
                    assert_eq!(
                        looked_up(&lookup, mesh, mode),
                        expected,
                        "{name}: mesh {mesh} in mode {mode}"
                    );
                    routed += usize::from(expected != NO_BUCKET);
                }
            }
            let keys: std::collections::BTreeSet<(u32, u32)> = meshes
                .iter()
                .zip(modes)
                .filter(|(_, mode)| **mode < MATERIAL_MODES)
                .map(|(mesh, mode)| (*mesh, *mode))
                .collect();
            assert_eq!(
                routed,
                keys.len(),
                "{name}: every key the table holds was asked"
            );
        }
    }

    /// A shared key keeps the **earlier** bucket, and a mesh with no bucket —
    /// between two that have one, or past every one — is [`NO_BUCKET`].
    ///
    /// Spelled out beside the comparison above, because an oracle and a lookup
    /// that both took the later bucket would agree with each other.
    #[test]
    fn the_bucket_lookup_keeps_the_first_bucket_and_routes_no_mesh_nowhere() {
        let lookup = bucket_lookup(&[3, 1, 3, 3], &[2, 2, 2, 0]).expect("a small lookup");
        assert_eq!(lookup[0], 4, "rows for meshes 0 through 3");
        assert_eq!(looked_up(&lookup, 3, 2), 0, "the first of buckets 0 and 2");
        assert_eq!(looked_up(&lookup, 3, 0), 3);
        assert_eq!(looked_up(&lookup, 1, 2), 1);
        for (mesh, mode) in [(0, 0), (2, 2), (1, 0), (3, 1), (4, 2), (u32::MAX, 0)] {
            assert_eq!(
                looked_up(&lookup, mesh, mode),
                NO_BUCKET,
                "mesh {mesh} mode {mode}"
            );
        }
        assert_eq!(
            bucket_lookup(&[], &[]),
            Some(vec![0]),
            "no buckets is a row count of zero and no rows"
        );
        assert_eq!(
            bucket_lookup(&[1, 2], &[0]),
            None,
            "a mode table of another length keys nothing"
        );
        assert_eq!(
            bucket_lookup(&[u32::MAX], &[0]),
            None,
            "a lookup a u32 cannot address is refused"
        );
    }

    /// **A survivor's level mesh routes as the walk routed it**: the instance
    /// names level 0, the level table names the mesh that draws, and the lookup
    /// is keyed on that mesh — so a mesh whose levels are separate mesh table
    /// entries reaches each level's bucket, per mode, and a level with no bucket
    /// of its own goes nowhere.
    #[test]
    fn a_level_mesh_reaches_its_levels_bucket_in_every_mode() {
        // Mesh 0's levels are meshes 0, 5 and 6; mesh 2 has none. Once per
        // mode, as the renderer lays a DAG out on a uniform-cut path.
        let bucket_meshes = [0u32, 5, 6, 2, 0, 5, 6, 2];
        let bucket_modes = [0u32, 0, 0, 0, 1, 1, 1, 1];
        let level_meshes = [0u32, 5, 6, 2, 7];
        let lookup = bucket_lookup(&bucket_meshes, &bucket_modes).expect("a small lookup");
        for (first_level, levels) in [(0usize, 3usize), (3, 1), (4, 1)] {
            for level in 0..levels {
                let mesh = level_meshes[first_level + level];
                for mode in 0..MATERIAL_MODES {
                    assert_eq!(
                        looked_up(&lookup, mesh, mode),
                        linear_route(&bucket_meshes, &bucket_modes, mesh, mode),
                        "level {level} of the run at {first_level}, mesh {mesh}, mode {mode}"
                    );
                }
            }
        }
        assert_eq!(looked_up(&lookup, 6, 1), 6, "mesh 0's top level, masked");
        assert_eq!(
            looked_up(&lookup, 7, 0),
            NO_BUCKET,
            "a level mesh with no bucket goes nowhere"
        );
    }

    /// A renderer whose meshes have no hierarchy is the ordinary case, and every
    /// index the shader can still form has to land inside the buffer.
    ///
    /// `first_level` names element zero of the level region for a flat mesh too,
    /// so a region packed at zero length would put that read past the end.
    #[test]
    fn the_empty_selection_regions_are_padded_to_one_record() {
        let packed = pack_tables(&[3], &[0], &[0], &[0], &[], &[], &[]).expect("addresses");
        let words = u32::try_from(packed.bytes.len() / 4).expect("small");
        assert!(
            packed.offsets.level_meshes_at < words,
            "the level region starts at word {} of a {words}-word buffer",
            packed.offsets.level_meshes_at
        );
        assert!(
            packed.offsets.level_groups_at < packed.offsets.level_meshes_at,
            "an empty group region still holds a record"
        );
        assert!(
            packed.offsets.mesh_levels_at < packed.offsets.level_groups_at,
            "an empty per-mesh region still holds a record"
        );
    }

    /// **The shader lays out its survivors-and-runs buffer where this module
    /// says**, region by region.
    ///
    /// The regions are addressed by arithmetic on both sides and nothing
    /// compares the two at run time: a shader whose starts moved in front of the
    /// runs would scatter into the words a geometry stage reads a start out of,
    /// and every draw would walk an instance index as if it were a word offset.
    /// So each accessor's body is held to the function here, and the functions
    /// are held to the order the layout table documents.
    #[test]
    fn the_shader_lays_out_the_runs_buffer_where_this_module_says() {
        let source = include_str!("../shaders/draw_gen.slang");
        for (accessor, body) in [
            (
                "uint route_word(uint survivor)",
                "return gen.visible_capacity + survivor;",
            ),
            ("uint runs_at()", "return 2 * gen.visible_capacity;"),
            (
                "uint draw_slot(uint region, uint bucket)",
                "return region * gen.bucket_count + bucket;",
            ),
            (
                "uint run_start_word(uint region, uint bucket)",
                "return 3 * gen.visible_capacity + draw_slot(region, bucket);",
            ),
            (
                "uint bucket_mesh_word(uint bucket)",
                "return run_start_word(DRAW_REGIONS, bucket);",
            ),
            (
                "uint chunk_start_word(uint region, uint bucket)",
                "return bucket_mesh_word(gen.bucket_count) + region * (gen.bucket_count + 1) + bucket;",
            ),
        ] {
            let spelled = format!("{accessor}\n{{\n    {body}\n}}");
            assert!(
                source.contains(&spelled),
                "draw_gen.slang does not define `{accessor}` as `{body}`, which is the layout \
                 `run_start_word`, `bucket_mesh_word` and `runs_at` here describe"
            );
        }
        let declaration = format!("static const uint NO_BUCKET = {NO_BUCKET:#x};");
        assert!(
            source.contains(&declaration),
            "draw_gen.slang does not declare `{declaration}`"
        );

        // The regions, in order and end to end: routes behind the survivors, one
        // capacity of runs behind the routes, and the starts behind the runs.
        let capacity = 17;
        assert_eq!(
            runs_at(capacity),
            2 * capacity,
            "a capacity of survivors and one of routes"
        );
        assert_eq!(
            run_start_word(capacity, 5, 0, 0),
            runs_at(capacity) + capacity,
            "one capacity of runs for every bucket together"
        );
        assert_eq!(
            run_start_word(capacity, 5, 1, 0),
            run_start_word(capacity, 5, 0, 4) + 1,
            "each region's starts directly behind the one before"
        );
        assert_eq!(
            bucket_mesh_word(capacity, 5, 0),
            run_start_word(capacity, 5, DRAW_REGIONS - 1, 4) + 1,
            "the buckets' meshes directly behind the last region's starts"
        );
        assert_eq!(
            bucket_mesh_word(capacity, 5, 4),
            bucket_mesh_word(capacity, 5, 0) + 4,
            "a word a bucket, in bucket order"
        );
        assert_eq!(
            chunk_start_word(capacity, 5, 0, 0),
            bucket_mesh_word(capacity, 5, 4) + 1,
            "the chunk starts directly behind the last bucket's mesh"
        );
        assert_eq!(
            chunk_start_word(capacity, 5, 1, 0),
            chunk_start_word(capacity, 5, 0, 5) + 1,
            "a region's chunk starts are a bucket longer than its buckets, for its end"
        );
        assert_eq!(
            runs_words(capacity, 5, false),
            Some(chunk_start_word(capacity, 5, DRAW_REGIONS - 1, 5) + 1),
            "and the buffer ends behind the last region's chunk end"
        );
        assert_eq!(
            face_runs_at(capacity, 5),
            chunk_start_word(capacity, 5, DRAW_REGIONS - 1, 5) + 1,
            "a point light's face runs start where the chunk starts end"
        );
        assert_eq!(
            runs_words(capacity, 5, true),
            Some(face_runs_at(capacity, 5) + 6 * capacity + 1),
            "six capacities of face runs and a word to spare"
        );
        assert_eq!(
            runs_words(u32::MAX / 2, 1, false),
            None,
            "a layout a u32 cannot index is refused"
        );
    }

    /// The argument words are in the order every API's own structure puts them,
    /// and a round trip through the bytes preserves all five — including the
    /// signed one, which is the field a naive `as u32` cast would flatten.
    #[test]
    fn the_argument_words_round_trip_in_the_order_the_apis_fixed() {
        let args = DrawIndexedArgs {
            index_count: 36,
            instance_count: 3,
            first_index: 12,
            vertex_offset: -7,
            first_instance: 0,
        };
        let bytes = args.to_bytes();
        assert_eq!(bytes.len(), 20, "sizeof(VkDrawIndexedIndirectCommand)");
        let uint_at =
            |offset: usize| u32::from_le_bytes(bytes[offset..offset + 4].try_into().expect("4"));
        assert_eq!(uint_at(0), 36, "index_count first");
        assert_eq!(uint_at(4), 3, "then instance_count");
        assert_eq!(uint_at(8), 12, "then first_index");
        assert_eq!(uint_at(12), (-7i32) as u32, "then the signed vertex_offset");
        assert_eq!(uint_at(16), 0, "then first_instance");
        assert_eq!(DrawIndexedArgs::from_bytes(&bytes), args);
    }

    /// The word indices this module implies and the ones the shader stores
    /// through must be the same, or the arguments are written into each other's
    /// fields and a driver reads a plausible, wrong draw.
    #[test]
    fn the_shader_names_the_same_word_indices_this_module_lays_out() {
        let source = include_str!("../shaders/draw_gen.slang");
        for (name, index) in [
            ("ARG_INDEX_COUNT", 0),
            ("ARG_INSTANCE_COUNT", 1),
            ("ARG_FIRST_INDEX", 2),
            ("ARG_VERTEX_OFFSET", 3),
            ("ARG_FIRST_INSTANCE", 4),
        ] {
            let declaration = format!("static const uint {name} = {index};");
            assert!(
                source.contains(&declaration),
                "draw_gen.slang does not declare `{declaration}`"
            );
        }
        let declaration = format!("static const uint DRAW_ARGS_WORDS = {DRAW_ARGS_WORDS};");
        assert!(
            source.contains(&declaration),
            "draw_gen.slang does not declare `{declaration}`"
        );
    }

    /// **The scatter's routing key is the mesh id and the material mode**, in
    /// the bits this crate writes them into.
    ///
    /// Three claims, and the third is the one a constant check alone would
    /// miss. The two `static const uint` lines have to be the host's numbers, or
    /// the shader reads the mode out of the wrong bits of
    /// [`GpuInstance::flags`](crate::mesh::GpuInstance::flags) and every
    /// instance answers mode zero — which routes a cutout into the opaque bucket
    /// and looks exactly like a scene with no cutout in it. And the lookup has
    /// to be indexed by **both** halves, at the row width [`bucket_lookup`]
    /// packs: a shader indexing by the mesh alone passes every layout check in
    /// this module and sends both twins to one bucket.
    #[test]
    fn the_scatter_routes_by_the_mesh_and_the_material_mode() {
        use crate::mesh::GpuInstance;

        let source = include_str!("../shaders/draw_gen.slang");
        for (name, value) in [
            (
                "INSTANCE_MATERIAL_MODE_SHIFT",
                GpuInstance::MATERIAL_MODE_SHIFT,
            ),
            (
                "INSTANCE_MATERIAL_MODE_MASK",
                GpuInstance::MATERIAL_MODE_MASK,
            ),
        ] {
            let declaration = format!("static const uint {name} = {value};");
            assert!(
                source.contains(&declaration),
                "draw_gen.slang does not declare `{declaration}`, so the pass reads the \
                 material mode out of bits the host does not write it into"
            );
        }
        let declaration = format!("static const uint MATERIAL_MODES = {MATERIAL_MODES};");
        assert!(
            source.contains(&declaration),
            "draw_gen.slang does not declare `{declaration}`, so its lookup rows are not the \
             width `bucket_lookup` packs them at"
        );
        for line in [
            "uint routed = bucket_for(mesh_id, mode);",
            "if (mesh >= tables[gen.bucket_lookup_at])",
            "return tables[gen.bucket_lookup_at + 1 + mesh * MATERIAL_MODES + mode];",
        ] {
            assert!(
                source.contains(line),
                "draw_gen.slang no longer reads `{line}`, so its routing is not keyed on the \
                 mesh and the mode the way `bucket_lookup` lays the lookup out, and a mesh's \
                 opaque and masked twins can collapse into one bucket"
            );
        }
    }

    /// The mesh-dispatch words are in the order every API's own structure puts
    /// them, and a round trip preserves all three.
    ///
    /// A driver reads these bytes as workgroup counts. Two of them swapped is a
    /// dispatch of `clusters` instances of `instances` clusters, which on a
    /// scene with one instance and one cluster is the same number and on any
    /// other is a frame that draws the wrong amount of geometry.
    #[test]
    fn the_mesh_dispatch_words_round_trip_in_the_order_the_apis_fixed() {
        let args = MeshTasksArgs {
            group_count_x: 5,
            group_count_y: 2,
            group_count_z: 1,
        };
        let bytes = args.to_bytes();
        assert_eq!(bytes.len(), 12, "sizeof(VkDrawMeshTasksIndirectCommandEXT)");
        let uint_at =
            |offset: usize| u32::from_le_bytes(bytes[offset..offset + 4].try_into().expect("4"));
        assert_eq!(uint_at(0), 5, "group_count_x first");
        assert_eq!(uint_at(4), 2, "then group_count_y");
        assert_eq!(uint_at(8), 1, "then group_count_z");
        assert_eq!(MeshTasksArgs::from_bytes(&bytes), args);
    }

    /// The word indices this module implies and the ones the shader stores
    /// through must be the same, for
    /// [`the_shader_names_the_same_word_indices_this_module_lays_out`]'s
    /// reason.
    ///
    /// [`the_shader_names_the_same_word_indices_this_module_lays_out`]: fn@the_shader_names_the_same_word_indices_this_module_lays_out
    #[test]
    fn the_shader_names_the_same_mesh_dispatch_word_indices_this_module_lays_out() {
        let source = include_str!("../shaders/draw_gen.slang");
        for (name, index) in [
            ("MESH_ARG_GROUP_X", 0),
            ("MESH_ARG_GROUP_Y", 1),
            ("MESH_ARG_GROUP_Z", 2),
        ] {
            let declaration = format!("static const uint {name} = {index};");
            assert!(
                source.contains(&declaration),
                "draw_gen.slang does not declare `{declaration}`"
            );
        }
        let declaration = format!("static const uint MESH_ARGS_WORDS = {MESH_ARGS_WORDS};");
        assert!(
            source.contains(&declaration),
            "draw_gen.slang does not declare `{declaration}`"
        );
    }

    /// **The regions, the modes and the per-region words are laid out where this
    /// module says**, in the shader that writes them.
    ///
    /// A region offset the host and the shader disagree about is a pass drawing
    /// another region's arguments: the early prepass drawing the late survivors,
    /// or a point light's face drawing its neighbour's casters — frames that
    /// look almost right, which is the worst way to be wrong.
    #[test]
    fn the_shader_lays_out_the_draw_regions_where_this_module_says() {
        let source = include_str!("../shaders/draw_gen.slang");
        for (name, value) in [
            ("DRAW_REGIONS", DRAW_REGIONS),
            ("EARLY_REGION", EARLY_REGION),
            ("LATE_REGION", LATE_REGION),
            ("FACE_REGION_BASE", FACE_REGION_BASE),
            ("DRAW_MODE_PLAIN", DrawMode::Plain.word()),
            ("DRAW_MODE_OCCLUSION", DrawMode::Occlusion.word()),
            ("DRAW_MODE_FACES", DrawMode::Faces.word()),
        ] {
            let declaration = format!("static const uint {name} = {value};");
            assert!(
                source.contains(&declaration),
                "draw_gen.slang does not declare `{declaration}`"
            );
        }
        for (accessor, body) in [
            (
                "uint count_word(uint region, uint bucket)",
                "return region * 4 * gen.bucket_count + bucket;",
            ),
            (
                "uint mesh_arg_word(uint region, uint bucket, uint slot)",
                "return region * 4 * gen.bucket_count + gen.bucket_count + bucket * MESH_ARGS_WORDS + slot;",
            ),
            (
                "uint arg_word(uint region, uint bucket, uint field)",
                "return draw_slot(region, bucket) * DRAW_ARGS_WORDS + field;",
            ),
            (
                "uint flat_arg_word(uint region, uint segment, uint slot)",
                "return gen.draw_regions * 4 * gen.bucket_count + (region * FLAT_SEGMENTS + segment) * MESH_ARGS_WORDS + slot;",
            ),
        ] {
            let spelled = format!("{accessor}\n{{\n    {body}\n}}");
            assert!(
                source.contains(&spelled),
                "draw_gen.slang does not define `{accessor}` as `{body}`"
            );
        }
        assert_eq!(
            DrawMode::Plain.regions(),
            1,
            "a plain generator is region 0"
        );
        assert_eq!(
            DrawMode::Occlusion.regions(),
            LATE_REGION + 1,
            "the camera's two phases are regions 1 and 2 beside region 0"
        );
        assert_eq!(DrawMode::Faces.regions(), DRAW_REGIONS);

        // The flat dispatches behind every region a generator allocates, a
        // region's segments end to end.
        let flat = format!("static const uint FLAT_SEGMENTS = {FLAT_SEGMENTS};");
        assert!(
            source.contains(&flat),
            "draw_gen.slang does not declare `{flat}`"
        );
        for regions in [DrawMode::Plain.regions(), DRAW_REGIONS] {
            assert_eq!(
                flat_args_word(5, regions, 0, 0, 0),
                regions * 4 * 5,
                "behind {regions} regions of counts and extents"
            );
            assert_eq!(
                flat_args_word(5, regions, 1, 0, 0),
                flat_args_word(5, regions, 0, FLAT_SEGMENTS - 1, 2) + 1,
                "each region's segments directly behind the one before"
            );
        }
    }
}
