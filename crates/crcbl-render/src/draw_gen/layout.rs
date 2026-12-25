//! Buffer, word and byte-offset accessors on [`DrawGen`].

use std::sync::atomic::Ordering;

use crcbl_hal::{BindGroupLayoutHandle, BufferHandle};
use crcbl_shaders::draw_gen::{self, DrawMode};

use super::pipelines::OcclusionPipelines;
use super::{DrawGen, SMALL_FEATURE_ONLY};

impl DrawGen {
    /// Buckets in the table, which is how many indirect calls a caller records.
    #[must_use]
    pub const fn bucket_count(&self) -> u32 {
        self.bucket_count
    }

    /// Instances the visible list holds, and so how many every bucket's run
    /// holds between them — see [`DrawGenDesc::instance_capacity`](super::DrawGenDesc::instance_capacity).
    #[must_use]
    pub const fn visible_capacity(&self) -> u32 {
        self.capacity
    }

    /// Which word of [`DrawGen::runs`] holds where bucket `bucket`'s run starts
    /// this frame, as the number `mesh.slang`'s `DrawConstants::start_at`
    /// carries.
    ///
    /// **The word, not the start.** The start is a per-frame number the
    /// draw-argument pass writes into this word — an absolute word index into
    /// the same buffer, never below [`runs_at`](Self::runs_at) — and the word is
    /// fixed at build, which is what lets a constant block written once name it.
    /// Past the survivors, their routes and the runs; see the module docs. A
    /// reader copying either back multiplies by four.
    ///
    /// The same for every generator a renderer builds from one bucket table and
    /// one capacity, which is what lets one set of constant blocks serve the
    /// camera, every shadow cull and every secondary view.
    #[must_use]
    pub const fn bucket_start_word(&self, bucket: u32) -> u32 {
        draw_gen::run_start_word(self.capacity, self.bucket_count, 0, bucket)
    }

    /// Which word holds where bucket `bucket`'s run of draw region `region`
    /// starts this frame — [`bucket_start_word`](Self::bucket_start_word) for a
    /// region past 0, on its terms exactly.
    ///
    /// [`draw_gen::DRAW_REGIONS`] regions of start words are laid out in every
    /// generator whatever it allocates, so this is the same for every generator
    /// one renderer builds.
    #[must_use]
    pub const fn region_start_word(&self, region: u32, bucket: u32) -> u32 {
        draw_gen::run_start_word(self.capacity, self.bucket_count, region, bucket)
    }

    /// Which word of [`DrawGen::runs`] holds where bucket `bucket`'s task
    /// chunks start in draw region `region` this frame —
    /// [`draw_gen::chunk_start_word`], the number
    /// [`ClusterDrawConstants::chunk_starts_at`](crcbl_shaders::meshlet::ClusterDrawConstants::chunk_starts_at)
    /// carries. `bucket` may be [`bucket_count`](Self::bucket_count), the
    /// region's end.
    ///
    /// The same for every generator one renderer builds, for
    /// [`region_start_word`](Self::region_start_word)'s reason.
    #[must_use]
    pub const fn chunk_start_word(&self, region: u32, bucket: u32) -> u32 {
        draw_gen::chunk_start_word(self.capacity, self.bucket_count, region, bucket)
    }

    /// Byte offset in [`DrawGen::counts`] of flat segment `segment`'s task
    /// dispatch in draw region `region` — what a flat call's
    /// [`DrawIndirect::offset`](crcbl_hal::DrawIndirect::offset) carries.
    /// Behind every region this generator allocates, so it differs between
    /// generators of one renderer; [`GeneratedDraws::flat_args_offset`](super::GeneratedDraws::flat_args_offset) is
    /// region 0's first, handed to the pass that draws them.
    #[must_use]
    pub const fn flat_args_offset(&self, region: u32, segment: u32) -> u64 {
        draw_gen::flat_args_word(self.bucket_count, self.mode.regions(), region, segment, 0) as u64
            * 4
    }

    /// Which word of [`DrawGen::runs`] holds bucket `bucket`'s mesh, as the
    /// number `mesh.slang`'s `DrawConstants::mesh_at` carries — filled every
    /// frame by the draw-argument pass from the bucket table.
    ///
    /// The same for every generator one renderer builds, for
    /// [`region_start_word`](Self::region_start_word)'s reason.
    #[must_use]
    pub const fn bucket_mesh_word(&self, bucket: u32) -> u32 {
        draw_gen::bucket_mesh_word(self.capacity, self.bucket_count, bucket)
    }

    /// How far region `region`'s argument structures sit behind region 0's, in
    /// bytes — what a draw of that region adds to
    /// [`args_offset`](Self::args_offset).
    #[must_use]
    pub const fn args_region_offset(&self, region: u32) -> u64 {
        region as u64 * self.bucket_count as u64 * draw_gen::DRAW_INDEXED_ARGS_BYTES as u64
    }

    /// How far region `region`'s draw counts and dispatch extents sit behind
    /// region 0's, in bytes — what a draw of that region adds to
    /// [`count_offset`](Self::count_offset) and
    /// [`mesh_args_offset`](Self::mesh_args_offset). A region is one count and
    /// one extent structure per bucket, so its counts and its extents move
    /// together.
    #[must_use]
    pub const fn counts_region_offset(&self, region: u32) -> u64 {
        region as u64 * self.bucket_count as u64 * (4 + draw_gen::MESH_ARGS_BYTES as u64)
    }

    /// What [`DrawGenDesc::mode`](super::DrawGenDesc::mode) built this generator for.
    #[must_use]
    pub const fn mode(&self) -> DrawMode {
        self.mode
    }

    /// Set 1 of the occlusion cull's layout — the farthest-depth pyramid's
    /// levels — which [`PyramidInputs::group`](super::PyramidInputs::group) is built against. `None` on a
    /// generator not built for [`DrawMode::Occlusion`].
    #[must_use]
    pub fn occlusion_layout(&self) -> Option<BindGroupLayoutHandle> {
        self.occlusion().map(|pipelines| pipelines.pyramid_layout)
    }

    /// The shared occlusion pipelines, on a generator built for
    /// [`DrawMode::Occlusion`] — `None` on any other, whatever the shared set
    /// carries, so a plain generator never dispatches them.
    pub(super) fn occlusion(&self) -> Option<&OcclusionPipelines> {
        if self.mode == DrawMode::Occlusion {
            self.pipelines.occlusion.as_ref()
        } else {
            None
        }
    }

    /// The mode `frame`'s dispatches were parametrised for by the last
    /// [`begin_frame_with`](Self::begin_frame_with) on that slot.
    ///
    /// # Panics
    ///
    /// If `frame` is not a slot this was built with.
    #[must_use]
    pub fn frame_mode(&self, frame: usize) -> DrawMode {
        match self.frame_modes[frame].load(Ordering::Relaxed) {
            SMALL_FEATURE_ONLY => DrawMode::Plain,
            word if word == DrawMode::Occlusion.word() => DrawMode::Occlusion,
            word if word == DrawMode::Faces.word() => DrawMode::Faces,
            _ => DrawMode::Plain,
        }
    }

    /// Whether `frame` dispatches `cull.slang`'s occlusion entry point — the two
    /// phases, or the small-feature test alone — and so must be recorded with
    /// [`add_occlusion_passes`](Self::add_occlusion_passes).
    ///
    /// # Panics
    ///
    /// If `frame` is not a slot this was built with.
    #[must_use]
    pub fn uses_occlusion_entry(&self, frame: usize) -> bool {
        let word = self.frame_modes[frame].load(Ordering::Relaxed);
        word == DrawMode::Occlusion.word() || word == SMALL_FEATURE_ONLY
    }

    /// The first word of the run region in [`DrawGen::runs`] — where bucket
    /// zero's run starts in every frame, and the floor of every other start.
    #[must_use]
    pub const fn runs_at(&self) -> u32 {
        draw_gen::runs_at(self.capacity)
    }

    /// Bytes of each frame's [`DrawGen::runs`] buffer: the survivors, their
    /// routes, one capacity of runs and a start word per bucket.
    #[must_use]
    pub const fn runs_size(&self) -> u64 {
        self.runs_words as u64 * 4
    }

    /// Byte offset of bucket `bucket`'s argument structure.
    #[must_use]
    pub const fn args_offset(&self, bucket: u32) -> u64 {
        bucket as u64 * draw_gen::DRAW_INDEXED_ARGS_BYTES as u64
    }

    /// Byte offset of bucket `bucket`'s draw count, which is at the front of the
    /// buffer [`DrawGen::counts`] hands back.
    #[must_use]
    pub const fn count_offset(&self, bucket: u32) -> u64 {
        bucket as u64 * 4
    }

    /// Byte offset of bucket `bucket`'s mesh-dispatch argument structure — what
    /// [`DrawIndirect::offset`](crcbl_hal::DrawIndirect::offset) carries in the
    /// call that reads it.
    ///
    /// **Past the one draw count per bucket** that shares the buffer, so this is
    /// never zero — see the module docs.
    #[must_use]
    pub const fn mesh_args_offset(&self, bucket: u32) -> u64 {
        self.bucket_count as u64 * 4 + bucket as u64 * draw_gen::MESH_ARGS_BYTES as u64
    }

    /// The buffer of per-bucket instance runs for `frame`, which the drawing
    /// pass's bind group names.
    ///
    /// The same buffer [`DrawGen::visible`] hands back: bucket `bucket`'s run
    /// starts at the word this frame wrote into word
    /// [`bucket_start_word`](Self::bucket_start_word)`(bucket)`, past the
    /// survivor list and its routes.
    ///
    /// # Panics
    ///
    /// If `frame` is not a slot this was built with.
    #[must_use]
    pub fn runs(&self, frame: usize) -> BufferHandle {
        self.runs[frame]
    }

    /// `frame`'s cull parameters — the frustum [`DrawGen::begin_frame`] wrote.
    ///
    /// # Panics
    ///
    /// If `frame` is not a slot this was built with.
    #[must_use]
    pub fn cull_params(&self, frame: usize) -> BufferHandle {
        self.cull_params[frame]
    }

    /// `frame`'s compacted visible list — `cull.slang`'s survivors, as indices
    /// into the instance array, in no particular order, in the **first
    /// [`visible_capacity`](Self::visible_capacity) words** of the buffer.
    ///
    /// The same buffer [`DrawGen::runs`] hands back; the routes, the per-bucket
    /// runs and their starts follow the survivors in it. See the module docs.
    ///
    /// # Panics
    ///
    /// If `frame` is not a slot this was built with.
    #[must_use]
    pub fn visible(&self, frame: usize) -> BufferHandle {
        self.runs[frame]
    }

    /// `frame`'s culling statistics: surviving instances in
    /// [`INSTANCE_SURVIVOR_WORD`](crcbl_shaders::cull::INSTANCE_SURVIVOR_WORD)
    /// and surviving clusters in
    /// [`CLUSTER_SURVIVOR_WORD`](crcbl_shaders::cull::CLUSTER_SURVIVOR_WORD).
    ///
    /// **Topic 03 §3.6's culling-stats readback is this buffer, on a delayed
    /// ring — the one readback the frame loop is allowed.** Both counters live
    /// here rather than in a buffer each so that stays one copy per frame.
    ///
    /// The instance count is the **true** one, which can exceed
    /// [`DrawGen::visible_capacity`] — so it is also where a scene that outgrew
    /// the list says so. The cluster count is what §3.5's amplification stage
    /// kept, and is zero on every path that has no amplification stage: the two
    /// indirect tails, and a device with `Features::MESH_SHADER` and no
    /// `Features::TASK_SHADER`.
    ///
    /// # Panics
    ///
    /// If `frame` is not a slot this was built with.
    #[must_use]
    pub fn visible_count(&self, frame: usize) -> BufferHandle {
        self.visible_count[frame]
    }

    /// `frame`'s indirect arguments, [`draw_gen::DRAW_INDEXED_ARGS_BYTES`] bytes per
    /// bucket. The same buffer [`GeneratedDraws::args`](super::GeneratedDraws::args) names.
    ///
    /// # Panics
    ///
    /// If `frame` is not a slot this was built with.
    #[must_use]
    pub fn args(&self, frame: usize) -> BufferHandle {
        self.args[frame]
    }

    /// `frame`'s per-bucket draw counts, in the **first
    /// [`bucket_count`](Self::bucket_count) words** of the buffer
    /// [`GeneratedDraws::counts`](super::GeneratedDraws::counts) names.
    ///
    /// # Panics
    ///
    /// If `frame` is not a slot this was built with.
    #[must_use]
    pub fn counts(&self, frame: usize) -> BufferHandle {
        self.counts[frame]
    }

    /// Every host-written table the draw-argument pass reads, in one buffer —
    /// the bucket table, the per-bucket cluster counts and
    /// topic 25's three selection tables.
    ///
    /// Shared by every frame, because all five are decided when a mesh becomes
    /// resident. Exposed for the reason the per-frame buffers are: the cluster
    /// counts are the only CPU-side half of an extent that is otherwise the
    /// GPU's, so a test with no GPU can still check the pass copied each
    /// bucket's own — [`table_offsets`](Self::table_offsets) is where each
    /// region starts.
    #[must_use]
    pub fn tables(&self) -> BufferHandle {
        self.tables
    }

    /// Where each region of [`tables`](Self::tables) begins, in words.
    #[must_use]
    pub const fn table_offsets(&self) -> draw_gen::TableOffsets {
        self.table_offsets
    }

    /// `frame`'s per-bucket mesh-dispatch arguments, at
    /// [`mesh_args_offset`](Self::mesh_args_offset)`(bucket)` in the buffer
    /// [`GeneratedDraws::counts`](super::GeneratedDraws::counts) names — the thing a test reads back to see that
    /// the extent the mesh path dispatched is the count culling produced rather
    /// than the instance pool's size.
    ///
    /// The same buffer [`DrawGen::counts`] hands back. **Not at offset zero**:
    /// the draw counts are in front of it.
    ///
    /// # Panics
    ///
    /// If `frame` is not a slot this was built with.
    #[must_use]
    pub fn mesh_args(&self, frame: usize) -> BufferHandle {
        self.counts[frame]
    }

    /// Topic 25's hysteresis state, for a caller binding it into a
    /// mesh pipeline that reads it.
    ///
    /// One buffer for every frame in flight, unlike everything else here that a
    /// caller binds — see [`DrawGen::group_state`](Self::group_state)'s field
    /// docs, which is where that is argued.
    #[must_use]
    pub fn group_state(&self) -> BufferHandle {
        self.group_state
    }

    /// The stride between two instances in that buffer, which is what
    /// [`ClusterDrawConstants::group_stride`] has to carry for the amplification
    /// stage to index it the same way this pass does.
    ///
    /// [`ClusterDrawConstants::group_stride`]: crcbl_shaders::meshlet::ClusterDrawConstants::group_stride
    #[must_use]
    pub const fn group_stride(&self) -> u32 {
        self.group_stride
    }
}
