//! The buffers, counters and facts a caller or test reads back.

use super::*;

impl ForwardRenderer {
    /// `frame`'s froxel grid buffer, for a test copying out what the clustering
    /// pass decided.
    ///
    /// # Panics
    ///
    /// If `frame` is not a slot this was built with.
    #[must_use]
    pub fn light_grid_buffer(&self, frame: usize) -> BufferHandle {
        self.primary.lights.grid(frame)
    }

    /// Where description mesh `mesh`'s clusters are in the cluster pool — every
    /// level of it, as one run — or `None` off the mesh path, where there is no
    /// cluster pool at all.
    ///
    /// The base a reader adds a `(level, cluster)` to in order to index
    /// [`cluster_selection`](Self::cluster_selection): the levels are laid down
    /// finest first and contiguously, so level `d` cluster `c` is at
    /// `base + (clusters of levels below d) + c`. A flat mesh is one level, so
    /// its run is its clusters and `c` indexes it directly.
    ///
    /// # Panics
    ///
    /// If `mesh` is past the end of the description this renderer was built
    /// from, on [`add_instance`](Self::add_instance)'s terms.
    #[must_use]
    pub fn cluster_range(&self, mesh: usize) -> Option<ClusterRange> {
        (!self.mesh_clusters.is_empty()).then(|| self.mesh_clusters[mesh])
    }

    /// The buffer `frame`'s amplification stage recorded its chosen cut into:
    /// one `u32` per resident cluster, `1` where the cluster was drawn.
    ///
    /// `None` where there is no amplification stage, which is every device that
    /// reports no [`Features::TASK_SHADER`] and every non-mesh geometry path.
    ///
    /// **This is topic 25's observable and nothing in the frame
    /// reads it.** A frame whose every cluster came from one level is a
    /// plausible picture and matches any golden blessed from it, so a golden
    /// cannot show per-cluster selection happening at all; this can. It is
    /// `TRANSFER_SRC`, and copying it out is the caller's to record.
    ///
    /// [`Features::TASK_SHADER`]: crcbl_hal::Features::TASK_SHADER
    #[must_use]
    pub fn cluster_selection(&self, frame: usize) -> Option<BufferHandle> {
        self.primary.cluster_selection.get(frame).copied()
    }

    /// The same, for `cascade`'s shadow pass: the cut that cascade's
    /// amplification stage chose this frame.
    ///
    /// **The shadow LOD bias' observable.** A budget the cascades merely *were
    /// passed* is a parameter; the cut they reached under it is the behaviour,
    /// and this is the only thing that carries it out of a frame — the colour
    /// pass overwrites [`cluster_selection`](Self::cluster_selection) after the
    /// cascades have run. Indexed and read exactly as that buffer is, through
    /// [`cluster_range`](Self::cluster_range).
    ///
    /// `None` where there is no amplification stage, and where `cascade` is not
    /// one of [`shadow::CASCADES`].
    #[must_use]
    pub fn shadow_selection(&self, frame: usize, cascade: usize) -> Option<BufferHandle> {
        self.shadow
            .shadow_selection
            .get(frame)
            .and_then(|cascades| cascades.get(cascade))
            .copied()
    }

    /// The buckets description mesh `mesh`'s levels draw through, finest first —
    /// element `d` is level `d`'s bucket, and it is empty on the mesh path.
    ///
    /// **This is the uniform cut's observable**, and it is the indirect
    /// arguments rather than a buffer of its own: `draw_gen.slang` scatters an
    /// instance into the bucket for the level it selected, so exactly one of
    /// these buckets comes out of a frame with a non-zero instance count and
    /// which one it is *is* the chosen level. A reader takes
    /// [`DrawGen::args_offset`](crate::draw_gen::DrawGen::args_offset) of each
    /// and looks at
    /// [`DrawIndexedArgs::instance_count`](crcbl_shaders::draw_gen::DrawIndexedArgs::instance_count).
    ///
    /// Empty on [`GeometryPath::MeshShader`], where a mesh is one bucket and the
    /// level is chosen per cluster instead — see
    /// [`cluster_selection`](Self::cluster_selection), which is that path's
    /// observable.
    ///
    /// **These are the buckets of the scene's first material mode** — `OPAQUE`
    /// in any scene that has an opaque material, since the table is every
    /// mesh's levels once per mode the scene holds, mode by mode in
    /// `DEPTH_MODES` order. An instance of another mode selects the same level
    /// and lands in that level's bucket in its own mode's run, which this does
    /// not name; every scene in this tree that reads this accessor is all
    /// opaque, so "exactly one of these has a non-zero instance count" holds for
    /// them as it always did.
    ///
    /// # Panics
    ///
    /// If `mesh` is past the end of the description this renderer was built
    /// from, on [`add_instance`](Self::add_instance)'s terms.
    #[must_use]
    pub fn level_buckets(&self, mesh: usize) -> &[u32] {
        if self.mesh_level_buckets.is_empty() {
            return &[];
        }
        &self.mesh_level_buckets[mesh]
    }

    /// `frame`'s indirect draw arguments, [`crcbl_shaders::draw_gen::DRAW_INDEXED_ARGS_BYTES`]
    /// bytes per bucket — what a reader of
    /// [`level_buckets`](Self::level_buckets) copies out.
    ///
    /// # Panics
    ///
    /// If `frame` is not a slot this renderer was built with.
    #[must_use]
    pub fn draw_args(&self, frame: usize) -> BufferHandle {
        self.primary.draws.args(frame)
    }

    /// `frame`'s survivor list for the primary camera and the culling
    /// statistics beside it — `cull.slang`'s entries, tags and all, in the first
    /// [`DrawGen::visible_capacity`](crate::DrawGen::visible_capacity) words of
    /// the first buffer, and their count in word
    /// [`INSTANCE_SURVIVOR_WORD`](crcbl_shaders::cull::INSTANCE_SURVIVOR_WORD)
    /// of the second — for a test holding the GPU's occlusion verdicts against
    /// [`crate::cull`]'s oracle. The first buffer holds the routes and runs
    /// behind the list; see [`crate::draw_gen`].
    ///
    /// # Panics
    ///
    /// If `frame` is not a slot this renderer was built with.
    #[must_use]
    pub fn camera_cull_buffers(&self, frame: usize) -> (BufferHandle, BufferHandle) {
        (
            self.primary.draws.visible(frame),
            self.primary.draws.visible_count(frame),
        )
    }

    /// What the primary camera's cull reads, as the oracle in [`crate::cull`]
    /// takes it: every instance slot the pool has handed out, and the whole mesh
    /// table — both decoded from the host's own copies of what was uploaded.
    #[must_use]
    pub fn cull_records(&self) -> (Vec<mesh::GpuInstance>, Vec<mesh::GpuMesh>) {
        (self.instances.records(), self.pool.table_entries())
    }

    /// The generator behind shadow cull `cull` — a cascade's below
    /// [`shadow::CASCADES`], a light slot's after —
    /// for a test reading back what a point light's face culls kept.
    ///
    /// # Panics
    ///
    /// If `cull` is not one of the renderer's shadow culls.
    #[must_use]
    pub fn shadow_generator(&self, cull: usize) -> &DrawGen {
        &self.shadow.shadow_draws[cull]
    }

    /// The primary camera's farthest-depth pyramid — every level's image, view
    /// and extent, level 1 first — or empty before a frame culled by occlusion.
    ///
    /// For a test reading a level back: the images carry `TRANSFER_SRC` for
    /// exactly that, and they hold the last frame's early depth once that frame
    /// has finished.
    #[must_use]
    pub fn occlusion_pyramid(&self) -> Vec<(crcbl_hal::ImageHandle, ImageViewHandle, (u32, u32))> {
        self.primary.occlusion_pyramid.level_images()
    }

    /// The cull and draw-argument passes, and the buffers they produce.
    ///
    /// What a caller reads the culling statistics out of — topic 03 §3.6's
    /// delayed readback ring is [`DrawGen::visible_count`] — and what
    /// `crcbl-vk`'s end-to-end suite copies back to check the generated
    /// arguments against the draws this pass used to record itself.
    #[must_use]
    pub const fn draws(&self) -> &DrawGen {
        &self.primary.draws
    }

    /// `frame`'s auto-exposure measurement: the bins the histogram pass filled
    /// and the exposure the reduce wrote out of them.
    ///
    /// What `crcbl`'s `mesh_e2e` copies back to check the histogram bin by bin
    /// against `crcbl_shaders::exposure`, on [`draws`](Self::draws)' terms — see
    /// [`ExposureBuffers`]. Both hold whatever the last frame that measured left
    /// there, so a frame drawn without
    /// [`RenderEffects::AUTO_EXPOSURE`](crate::RenderEffects::AUTO_EXPOSURE)
    /// hands back the frame before it rather than nothing.
    ///
    /// # Panics
    ///
    /// If `frame` is not a slot this renderer was built with.
    #[must_use]
    pub fn exposure_buffers(&self, frame: usize) -> ExposureBuffers {
        self.primary.auto_exposure.buffers(frame)
    }

    /// `frame`'s froxel column: the buffers the froxel volume's
    /// three passes write, and the block they read.
    ///
    /// What `crcbl`'s `mesh_e2e` copies back to check the column froxel by
    /// froxel against `crcbl_shaders::volumetric`, on
    /// [`draws`](Self::draws)' terms — see [`FroxelBuffers`].
    ///
    /// # Panics
    ///
    /// If `frame` is not a slot this renderer was built with.
    #[must_use]
    pub fn froxel_buffers(&self, frame: usize) -> FroxelBuffers {
        self.primary.volumetric.buffers(frame)
    }

    /// Which [`GeometryPath`] this renderer was **built for** — not what the
    /// device reports, but what it actually built.
    ///
    /// The device may prefer a path below its capability ceiling when a higher
    /// one uses emulation. This reports the preference actually built, rather
    /// than the ceiling: [`GeometryPath::MeshShader`] here means
    /// `build` created a mesh pipeline out of `mesh_cluster.slang` and its
    /// cluster buffers, and created **no** raster pipeline for the pass to fall
    /// back to. So a frame this renderer drew came out of a mesh stage, and a
    /// silent degradation is not a state it has — which is the claim a golden
    /// image on its own could never make, because a fall-through draws the same
    /// picture.
    #[must_use]
    pub const fn geometry_path(&self) -> GeometryPath {
        match self.emit {
            EmitTail::Mesh => GeometryPath::MeshShader,
            EmitTail::Count => GeometryPath::IndirectCount,
            EmitTail::PerBatch => GeometryPath::IndirectPerBatch,
        }
    }

    /// Whether this renderer **built** §3.5's per-cluster cull — an
    /// amplification stage in front of the mesh stage, rejecting a surviving
    /// instance's back-facing and off-screen clusters.
    ///
    /// `false` on the two indirect tails, which draw index ranges and have no
    /// stage to put it in, and on a device with `Features::MESH_SHADER` and no
    /// `Features::TASK_SHADER` — a real and supported state, not a degradation:
    /// that device draws every cluster of every surviving instance and the
    /// picture is the same one.
    ///
    /// The instance cull runs on every path either way, and is unaffected by
    /// this.
    ///
    /// It is asked of the renderer rather than of the device for
    /// [`ForwardRenderer::geometry_path`]'s reason: this reports what was
    /// built, so `true` means
    /// [`DrawGen::visible_count`](crate::draw_gen::DrawGen::visible_count)'s
    /// cluster word is a number the frame produced rather than the zero the
    /// clearing pass left.
    #[must_use]
    pub const fn culls_clusters(&self) -> bool {
        self.culls_clusters
    }

    /// Whether this renderer can choose **which level** of a
    /// [`Geometry::Dag`] mesh an object is drawn at, and therefore whether
    /// [`ForwardRenderer::add_instance`] may be given one at all.
    ///
    /// Topic 25's selection happens in the amplification stage where
    /// there is one, and in the cull pass where the tail is indirect and a level
    /// is an ordinary index range. **One device shape has neither**: a mesh stage
    /// with [`Features::MESH_SHADER`](crcbl_hal::Features::MESH_SHADER) and no
    /// [`Features::TASK_SHADER`](crcbl_hal::Features::TASK_SHADER) draws through
    /// `mesh_cluster.slang`'s un-amplified `meshMain`, which emits every cluster
    /// of the bucket — and a DAG's bucket is every level end to end, so the frame
    /// is several overlapping copies of one surface. That is a real and supported
    /// device state rather than a degradation, so this reports it instead of
    /// refusing to build.
    ///
    /// A [`Geometry::Flat`] mesh is one level and is unaffected: its clusters
    /// carry [`ClusterSelect::ALWAYS`] and every path draws it from every camera,
    /// which is why this is asked only before placing a DAG.
    ///
    /// Asked of the renderer rather than of the device for
    /// [`ForwardRenderer::culls_clusters`]' reason: it reports what was built.
    ///
    /// [`ClusterSelect::ALWAYS`]: crcbl_shaders::cluster_select::ClusterSelect::ALWAYS
    #[must_use]
    pub const fn selects_levels(&self) -> bool {
        !self.emit.is_mesh() || self.culls_clusters
    }

    /// Which frame-in-flight slot the last [`ForwardRenderer::begin_frame`]
    /// rotated to, which is the slot every per-frame buffer is indexed by.
    #[must_use]
    pub const fn frame(&self) -> usize {
        self.frame
    }

    /// What the last [`add_passes`](Self::add_passes) recorded, and what it
    /// cannot know.
    ///
    /// Zero draws until a frame has been built: this reports what was recorded,
    /// not what a frame would record.
    ///
    /// # The triangles are [`None`] here, on every geometry path
    ///
    /// Every draw this renderer records except the full-screen passes' and the
    /// debug draw layer's is **indirect**:
    /// the instance count and the index range live in the argument buffer
    /// `draw_gen.slang` wrote, so the CPU records the call and learns nothing
    /// about what it covered. That is true of
    /// [`GeometryPath::MeshShader`] and of
    /// both indirect tails alike — the three differ in which call is recorded,
    /// not in who decides the counts — so
    /// [`FrameCounters::triangles`](crate::counters::FrameCounters::triangles)
    /// is [`None`] whatever the device supports. Nothing counts a triangle on
    /// the GPU either, and a cluster count times a nominal triangles-per-cluster
    /// would read as authoritative and be neither.
    ///
    /// # The instances drawn come back off the GPU, a few frames late
    ///
    /// [`FrameCounters::drawn`](crate::counters::FrameCounters::drawn) is
    /// `cull.slang`'s survivor count, off [`crate::cull_stats`]'s delayed ring,
    /// plus the frame's direct draws — the ones here whose instance the CPU
    /// knows about, and the ones that are also in
    /// [`instances`](crate::counters::FrameCounters::instances). So the pair is
    /// comparable: the same quantity submitted and kept.
    ///
    /// **The camera's cull alone.** The shadow culls test other frustums and
    /// their survivors are counted into buffers of their own; adding them here
    /// would give a "drawn" larger than "submitted" on any frame with a shadow
    /// in it.
    ///
    /// It is [`None`] — the row says `indirect` — for the first few frames of a
    /// renderer's life, while the ring has not come round, and for good on a
    /// device that would not give out a readback.
    /// [`cull_frame`](crate::counters::FrameCounters::cull_frame) is which frame
    /// the number is about whenever there is one.
    ///
    /// [`FrameCounters::instances`](crate::counters::FrameCounters::instances)
    /// is known and is the "submitted" half: the live instances
    /// [`add_passes`](Self::add_passes) hands the cull dispatches, plus the
    /// frame's direct draws — every full-screen pass's triangle and the debug
    /// draw layer's line list.
    #[must_use]
    pub fn counters(&self) -> FrameCounters {
        if self.recorded_draws == 0 {
            return FrameCounters::default();
        }
        let stats = self.cull_stats();
        let direct = self.direct_draws();
        FrameCounters {
            draws: self.recorded_draws,
            instances: self.instances.len() as u64 + direct,
            // Each direct draw is submitted and drawn, and none of them is in
            // the cull's count — they are draws of one instance, added on both
            // sides so the two halves of the row measure the same thing. Off the
            // frame that *was* recorded rather than off a constant, so a frame
            // with an effect switched off does not count a triangle it never
            // submitted.
            // Less what the occlusion cull's second phase rejected, which were
            // survivors of the frustum and were not drawn.
            drawn: stats
                .map(|stats| stats.instances.saturating_sub(stats.occlusion.late_rejects) + direct),
            triangles: None,
            // The survivors alone: the panel row is "clusters drawn", and the
            // frustum and cone rejection counts beside them are a different
            // question — `CullStats::clusters` carries all three for a caller
            // that wants the split, which `apps/quarry`'s own panel row is.
            clusters: stats
                .and_then(|stats| stats.clusters)
                .map(|cull| cull.survivors),
            cull_frame: stats.map(|stats| stats.frame),
        }
    }

    /// The draws this renderer records **directly** — the ones whose instance
    /// the CPU knows about, as opposed to the indirect calls whose counts live
    /// in a buffer a shader wrote.
    ///
    /// Every full-screen pass's over-sized triangle, plus the debug draw
    /// layer's line list on a frame that has one. One instance each, which is
    /// why [`counters`](Self::counters) adds this to both halves of its
    /// submitted/drawn pair.
    pub(super) fn direct_draws(&self) -> u64 {
        self.recorded_fullscreen * FULLSCREEN_DRAWS
            + self.recorded_debug_draw
            + self.recorded_tile_clears
            + self.recorded_water_draws
    }

    /// What the camera's cull kept, on the frame the ring has reached.
    ///
    /// Topic 03 §3.6's one permitted readback, and [`None`] until it has come
    /// round — see [`crate::cull_stats`] for the latency and for what makes it
    /// free of any wait. [`counters`](Self::counters) is where this reaches the
    /// panel; it is exposed on its own because the frame number and the cluster
    /// word are both things a test asserts about directly.
    #[must_use]
    pub fn cull_stats(&self) -> Option<crate::cull_stats::CullStats> {
        self.cull_stats.as_ref().and_then(CullStatsRing::latest)
    }
}
