//! Render-graph pass recording for [`DrawGen`].

use std::sync::atomic::Ordering;

use crcbl_hal::{ComputePipelineHandle, PipelineLayoutHandle, ResourceState};
use crcbl_shaders::draw_gen::DrawMode;
use crcbl_shaders::{clear_counters, cull as cull_shader, draw_gen};

use crate::graph::{BufferId, ImportedBuffer, RenderGraph};

use super::{DrawGen, GeneratedDraws, PyramidInputs, SMALL_FEATURE_ONLY};

impl DrawGen {
    /// The maximum number of passes [`add_passes`](Self::add_passes) adds to a
    /// frame: the clear, the cull, and the route, prefix-sum and scatter passes.
    ///
    /// A ceiling rather than an exact count: a frame that tests no instance
    /// omits the cull and scatter passes and adds only the clear, route and
    /// prefix-sum ones. This upper bound is what a caller sizing
    /// [`PassTimers`](crate::timing::PassTimers) adds up — see
    /// [`MAX_TIMED_PASSES`](crate::timing::MAX_TIMED_PASSES).
    pub const MAX_PASSES: u32 = 5;

    /// How many dispatches [`add_passes`](Self::add_passes) records for a frame
    /// that tests at least one instance: the clear, the cull, and the
    /// draw-argument pass's route, prefix sum and scatter.
    ///
    /// One per pass of [`MAX_PASSES`](Self::MAX_PASSES), which is the same
    /// number: a frame that tests no instance records neither the cull's nor
    /// the scatter's, since a dispatch of no workgroups is one Metal rejects.
    pub const DISPATCHES: u32 = 5;

    /// Passes [`add_late_passes`](Self::add_late_passes) adds at most: the
    /// second occlusion phase, the late scatter and the finish.
    pub const LATE_PASSES: u32 = 3;

    /// Adds the cull and draw-argument passes to `graph` and returns what the
    /// caller's render pass draws from.
    ///
    /// The barriers between the three — including the transition into
    /// [`ResourceState::IndirectArgument`] — are the graph's, computed from the
    /// accesses declared here and the ones the caller declares on the
    /// [`GeneratedDraws`] ids.
    ///
    /// # Panics
    ///
    /// If `frame` is not a slot this was built with.
    pub fn add_passes(
        &self,
        graph: &mut RenderGraph<'_>,
        frame: usize,
        instance_count: u32,
    ) -> GeneratedDraws {
        let word = self.frame_modes[frame].load(Ordering::Relaxed);
        assert!(
            word != DrawMode::Occlusion.word() && word != SMALL_FEATURE_ONLY,
            "frame {frame} was begun with the occlusion culls, whose passes are \
             `add_occlusion_passes`"
        );
        self.record_passes(graph, frame, instance_count, None)
    }

    /// [`add_passes`](Self::add_passes) for a frame
    /// [`begin_frame_with`](Self::begin_frame_with) began with
    /// [`FrameCull::Occlusion`](super::FrameCull::Occlusion): the cull is the first occlusion phase against
    /// `pyramid`, which it reads before this frame's reduction passes write it.
    ///
    /// The draws it returns are the **early** ones — region
    /// [`draw_gen::EARLY_REGION`] — until [`add_late_passes`](Self::add_late_passes)
    /// has closed the frame; a frame whose occlusion is off and whose
    /// small-feature test is on draws region 0 from here directly.
    ///
    /// # Panics
    ///
    /// If `frame` is not a slot this was built with, or was not begun with
    /// [`FrameCull::Occlusion`](super::FrameCull::Occlusion).
    pub fn add_occlusion_passes(
        &self,
        graph: &mut RenderGraph<'_>,
        frame: usize,
        instance_count: u32,
        pyramid: &PyramidInputs<'_>,
    ) -> GeneratedDraws {
        let word = self.frame_modes[frame].load(Ordering::Relaxed);
        assert!(
            word == DrawMode::Occlusion.word() || word == SMALL_FEATURE_ONLY,
            "frame {frame} was not begun with the occlusion culls"
        );
        let occlusion = self
            .occlusion()
            .unwrap_or_else(|| unreachable!("begin_frame_with checked the generator's mode"));
        self.record_passes(
            graph,
            frame,
            instance_count,
            Some(CullPhase {
                early: occlusion.early,
                layout: occlusion.cull_pipeline_layout,
                pyramid,
            }),
        )
    }

    /// The second occlusion phase and the late draw arguments, after this
    /// frame's farthest-depth pyramid has been reduced from the early prepass.
    ///
    /// Three passes: `cull.slang`'s `lateMain` tests every survivor the first
    /// phase marked against `pyramid`, `draw_gen.slang`'s late scatter appends
    /// the ones it rescued behind each bucket's early run, and its finish writes
    /// region [`draw_gen::LATE_REGION`]'s counts and region 0's — the early and
    /// late draws together, which is what the forward pass draws. A frame that
    /// tests no instance records the finish alone, because region 0 still needs
    /// its zeroes written.
    ///
    /// # Panics
    ///
    /// If `frame` is not a slot this was built with, or was not begun with
    /// occlusion on.
    pub fn add_late_passes(
        &self,
        graph: &mut RenderGraph<'_>,
        frame: usize,
        instance_count: u32,
        draws: &GeneratedDraws,
        pyramid: &PyramidInputs<'_>,
    ) {
        assert_eq!(
            self.frame_modes[frame].load(Ordering::Relaxed),
            DrawMode::Occlusion.word(),
            "frame {frame} was not begun with the occlusion culls on"
        );
        let occlusion = self
            .occlusion()
            .unwrap_or_else(|| unreachable!("begin_frame_with checked the generator's mode"));
        let groups = instance_count.div_ceil(cull_shader::WORKGROUP_SIZE);
        if groups != 0 {
            let cull_group = self.cull_groups[frame];
            let pyramid_group = pyramid.group;
            let layout = occlusion.cull_pipeline_layout;
            let pipeline = occlusion.late;
            let mut pass = graph
                .add_compute_pass("occlusion-late")
                .use_buffer(draws.runs_id, ResourceState::ShaderReadWrite)
                .use_buffer(draws.visible_count_id, ResourceState::ShaderReadWrite);
            for &level in pyramid.levels {
                pass = pass.read_image(level);
            }
            pass.execute(move |ctx| {
                let encoder = ctx.encoder();
                encoder.bind_compute_pipeline(pipeline);
                encoder.bind_group(0, cull_group, &[], layout);
                encoder.bind_group(1, pyramid_group, &[], layout);
                encoder.dispatch(groups, 1, 1);
            });
        }
        let gen_layout = self.pipelines.gen_pipeline_layout;
        let gen_group = self.gen_groups[frame];
        for (label, pipeline, groups) in [
            (
                "draw-late-scatter",
                occlusion.late_scatter,
                instance_count.div_ceil(draw_gen::WORKGROUP_SIZE),
            ),
            ("draw-late-finish", occlusion.late_finish, 1),
        ] {
            if groups == 0 {
                continue;
            }
            graph
                .add_compute_pass(label)
                .read_buffer(draws.visible_count_id)
                .use_buffer(draws.runs_id, ResourceState::ShaderReadWrite)
                .use_buffer(draws.args_id, ResourceState::ShaderReadWrite)
                .use_buffer(draws.counts_id, ResourceState::ShaderReadWrite)
                .use_buffer(draws.group_state_id, ResourceState::ShaderReadWrite)
                .execute(move |ctx| {
                    let encoder = ctx.encoder();
                    encoder.bind_compute_pipeline(pipeline);
                    encoder.bind_group(0, gen_group, &[], gen_layout);
                    encoder.dispatch(groups, 1, 1);
                });
        }
    }

    /// The clear, the cull and the three draw-argument passes, with the cull
    /// either `cull.slang`'s frustum entry point or `occlusion`'s first phase
    /// over the pyramid it names.
    fn record_passes(
        &self,
        graph: &mut RenderGraph<'_>,
        frame: usize,
        instance_count: u32,
        occlusion: Option<CullPhase<'_>>,
    ) -> GeneratedDraws {
        let buffers = self.import_buffers(graph, frame);
        self.add_clear_pass(graph, frame, &buffers);
        self.add_cull_pass(graph, frame, instance_count, occlusion, &buffers);
        self.add_draw_args_passes(graph, frame, instance_count, &buffers);

        GeneratedDraws {
            args: self.args[frame],
            args_id: buffers.args,
            counts: self.counts[frame],
            counts_id: buffers.counts,
            flat_args_offset: self.flat_args_offset(0, 0),
            runs_id: buffers.runs,
            group_state_id: buffers.group_state,
            visible_count_id: buffers.visible_count,
        }
    }

    /// Imports this frame's buffers, each in the state the previous frame that
    /// used the slot left it in.
    fn import_buffers(&self, graph: &mut RenderGraph<'_>, frame: usize) -> FrameBuffers {
        // Each buffer arrives in the state the *previous* frame that used this
        // slot left it in, which is the state declared as final below. Vacuous
        // on the first frame, when nothing has been written and there is nothing
        // to order against, and the real prior use on every later one.
        let import = |graph: &mut RenderGraph<'_>, label: &str, buffer, state| {
            graph.import_buffer(
                label,
                ImportedBuffer {
                    buffer,
                    initial: state,
                    final_state: state,
                },
            )
        };
        let visible_count = import(
            graph,
            "cull-count",
            self.visible_count[frame],
            ResourceState::ShaderRead,
        );
        // The survivor list and the per-bucket runs are one buffer, so they are
        // one id: importing it twice would give the graph two independent
        // histories of one resource and a barrier computed from half of it.
        let runs = import(
            graph,
            "visible-and-bucket-runs",
            self.runs[frame],
            ResourceState::ShaderRead,
        );
        let args = import(
            graph,
            "draw-args",
            self.args[frame],
            ResourceState::IndirectArgument,
        );
        // The draw counts and the mesh-dispatch extents, likewise.
        let counts = import(
            graph,
            "draw-counts-and-mesh-dispatch-args",
            self.counts[frame],
            ResourceState::IndirectArgument,
        );
        // **Not indexed by `frame`**, and that is the point: this one buffer is
        // what carries a decision from the previous frame into this one. It
        // arrives in `ShaderReadWrite` because that is what the last frame left
        // it in — and on the very first frame because that is what
        // the start-up fill left it in, which is why that copy ends with a
        // barrier rather than in `TransferDst`. `ResourceState::needs_barrier`
        // answers `true` for any
        // transition touching a write — so the first barrier of this frame
        // carries a source scope covering that frame's writes and the mesh
        // stage's reads of them, whether or not that frame is still in flight.
        let group_state = import(
            graph,
            "lod-group-state",
            self.group_state,
            ResourceState::ShaderReadWrite,
        );
        FrameBuffers {
            visible_count,
            runs,
            args,
            counts,
            group_state,
        }
    }

    /// Records the frame's `clear-counters` pass.
    fn add_clear_pass(&self, graph: &mut RenderGraph<'_>, frame: usize, buffers: &FrameBuffers) {
        // The zero every atomic below counts up from, and the first thing in the
        // frame that touches any of the three. Its barrier into the cull pass is
        // the graph's, out of the `ShaderReadWrite` declared on both sides.
        let clear_pipeline = self.pipelines.clear_pipeline;
        let clear_layout = self.pipelines.clear_pipeline_layout;
        let clear_group = self.clear_groups[frame];
        // The longest of the three buffers: the arguments, one structure per
        // bucket per region, or for a small table the counts and extents with
        // the flat task dispatches behind them. `new` refuses a table with no
        // buckets, so this is never the empty dispatch Metal rejects.
        let regions = self.mode.regions();
        let clear_groups = (regions * self.bucket_count * draw_gen::DRAW_ARGS_WORDS as u32)
            .max(draw_gen::flat_args_word(
                self.bucket_count,
                regions,
                regions,
                0,
                0,
            ))
            .div_ceil(clear_counters::WORKGROUP_SIZE);
        graph
            .add_compute_pass("clear-counters")
            .use_buffer(buffers.visible_count, ResourceState::ShaderReadWrite)
            .use_buffer(buffers.args, ResourceState::ShaderReadWrite)
            // Both regions of it: the counts and the mesh-dispatch extents are
            // one buffer and therefore one declaration.
            .use_buffer(buffers.counts, ResourceState::ShaderReadWrite)
            .execute(move |ctx| {
                let encoder = ctx.encoder();
                encoder.bind_compute_pipeline(clear_pipeline);
                encoder.bind_group(0, clear_group, &[], clear_layout);
                encoder.dispatch(clear_groups, 1, 1);
            });
    }

    /// Records the frame's `cull` pass.
    fn add_cull_pass(
        &self,
        graph: &mut RenderGraph<'_>,
        frame: usize,
        instance_count: u32,
        occlusion: Option<CullPhase<'_>>,
        buffers: &FrameBuffers,
    ) {
        let (cull_pipeline, cull_layout, pyramid_group) = match occlusion {
            Some(occlusion) => (
                occlusion.early,
                occlusion.layout,
                Some(occlusion.pyramid.group),
            ),
            None => (
                self.pipelines.cull_pipeline,
                self.pipelines.cull_pipeline_layout,
                None,
            ),
        };
        let cull_group = self.cull_groups[frame];
        let cull_groups = instance_count.div_ceil(cull_shader::WORKGROUP_SIZE);
        // Omit an empty pass, not just its dispatch: Metal still creates an
        // encoder for a graph pass, and strict validation rejects ending one
        // without work. The clear and argument-generation passes remain needed
        // to erase the preceding frame's counts and populate zero draws.
        if cull_groups != 0 {
            let mut pass = graph
                .add_compute_pass("cull")
                // `ShaderReadWrite` rather than a write-only state for both: a
                // storage-buffer descriptor permits reads whatever the shader does
                // with it, and the counter is genuinely read-modify-written.
                .use_buffer(buffers.runs, ResourceState::ShaderReadWrite)
                .use_buffer(buffers.visible_count, ResourceState::ShaderReadWrite);
            // The previous frame's pyramid, read before this frame's reduction
            // writes over it: the declaration is what orders the two.
            for &level in occlusion.map_or(&[][..], |occlusion| occlusion.pyramid.levels) {
                pass = pass.read_image(level);
            }
            pass.execute(move |ctx| {
                let encoder = ctx.encoder();
                encoder.bind_compute_pipeline(cull_pipeline);
                encoder.bind_group(0, cull_group, &[], cull_layout);
                if let Some(group) = pyramid_group {
                    encoder.bind_group(1, group, &[], cull_layout);
                }
                encoder.dispatch(cull_groups, 1, 1);
            });
        }
    }

    /// Records the three draw-argument passes: route, prefix sum and scatter.
    fn add_draw_args_passes(
        &self,
        graph: &mut RenderGraph<'_>,
        frame: usize,
        instance_count: u32,
        buffers: &FrameBuffers,
    ) {
        let gen_layout = self.pipelines.gen_pipeline_layout;
        let gen_group = self.gen_groups[frame];
        // One `binMain` invocation owns bucket `i` *and* routes visible instance
        // `i`, so its dispatch covers the larger of the two — and is never empty,
        // because the static half of every bucket's arguments has to be written
        // even for a frame that culled everything.
        let bin_groups = instance_count
            .max(self.bucket_count)
            .div_ceil(draw_gen::WORKGROUP_SIZE);
        // `scatterMain` only scatters, and the survivors are at most the tested
        // instances.
        let scatter_groups = instance_count.div_ceil(draw_gen::WORKGROUP_SIZE);
        // **Three passes, not three dispatches in one**, and the difference is
        // the whole of whether this works on every device. Each stage reads what
        // the one before it wrote — `startsMain` the routes and counts
        // `binMain` finished, `scatterMain` the starts — and a dependency a pass
        // does not declare is one the device is not told about: `crcbl-vk`
        // records explicit pipeline barriers, and a driver may run commands with
        // no barrier between them in any order it likes. Recorded as one pass,
        // an NVIDIA GeForce MX550 (615.71.09) ran the prefix sum and the scatter
        // against buffers the routing dispatch had not written yet, so every
        // bucket's start collapsed onto the run region's first word — while
        // lavapipe, which runs commands in order, passed every check. As three
        // passes over the same declarations the graph puts a barrier on each
        // buffer between them, as it does between the cull and this.
        //
        // Every pass declares all four written buffers, because every pass binds
        // the one group that names them.
        let passes = [
            ("draw-args", self.pipelines.bin_pipeline, bin_groups),
            ("draw-starts", self.pipelines.starts_pipeline, 1),
            (
                "draw-scatter",
                self.pipelines.scatter_pipeline,
                scatter_groups,
            ),
        ];
        for (label, pipeline, groups) in passes {
            // No instances tested is no survivors to scatter: omit that pass
            // for the same reason as the cull's.
            if groups == 0 {
                continue;
            }
            graph
                .add_compute_pass(label)
                .read_buffer(buffers.visible_count)
                // Read for the survivor list and written for the routes, the runs
                // and their starts, which share it — one declaration, and
                // `ShaderReadWrite` is what it really is.
                .use_buffer(buffers.runs, ResourceState::ShaderReadWrite)
                .use_buffer(buffers.args, ResourceState::ShaderReadWrite)
                .use_buffer(buffers.counts, ResourceState::ShaderReadWrite)
                .use_buffer(buffers.group_state, ResourceState::ShaderReadWrite)
                .execute(move |ctx| {
                    let encoder = ctx.encoder();
                    encoder.bind_compute_pipeline(pipeline);
                    encoder.bind_group(0, gen_group, &[], gen_layout);
                    encoder.dispatch(groups, 1, 1);
                });
        }
    }
}

/// The frame's imported buffers, in the state the previous frame left them.
struct FrameBuffers {
    visible_count: BufferId,
    runs: BufferId,
    args: BufferId,
    counts: BufferId,
    group_state: BufferId,
}

/// The occlusion cull a frame records in place of the frustum one: the early
/// occlusion pipeline, its layout, and the pyramid it reads.
#[derive(Clone, Copy)]
struct CullPhase<'a> {
    early: ComputePipelineHandle,
    layout: PipelineLayoutHandle,
    pyramid: &'a PyramidInputs<'a>,
}
