//! Shared bind-group layouts and compute pipelines for [`DrawGen`](super::DrawGen).

use std::sync::Arc;

use crcbl_hal::{
    BindGroupLayoutDesc, BindGroupLayoutEntry, BindGroupLayoutHandle, BindingFlags, BindingKind,
    ComputePipelineHandle, Device, HalError, ImageViewType, PipelineLayoutDesc,
    PipelineLayoutHandle, SampleType, ShaderStages, check_portable_storage_buffers,
};
use crcbl_shaders::{
    CLEAR_COUNTERS, CULL, DRAW_GEN, clear_counters, cull as cull_shader, draw_gen,
};

use crate::compute::{compute_pipeline, compute_pipeline_entry};
use crate::layout_entry::{UINT_STRIDE, storage, uniform};
use crate::pipeline_batch;

use super::Rollback;

/// The two occlusion phases' cull pipelines and the late draw-argument ones.
#[derive(Debug)]
pub(super) struct OcclusionPipelines {
    /// Set 1 of the cull layout: the farthest-depth pyramid's levels.
    pub(super) pyramid_layout: BindGroupLayoutHandle,
    /// The cull's set 0 and the pyramid's set 1.
    pub(super) cull_pipeline_layout: PipelineLayoutHandle,
    pub(super) early: ComputePipelineHandle,
    pub(super) late: ComputePipelineHandle,
    pub(super) late_scatter: ComputePipelineHandle,
    pub(super) late_finish: ComputePipelineHandle,
}

/// The clearing, cull and draw-argument pipelines, before the occlusion
/// phases' are added beside them.
struct PassPipelines {
    clear_pipeline: ComputePipelineHandle,
    cull_pipeline: ComputePipelineHandle,
    bin_pipeline: ComputePipelineHandle,
    starts_pipeline: ComputePipelineHandle,
    scatter_pipeline: ComputePipelineHandle,
}

/// The layouts and compute pipelines a [`DrawGen`](super::DrawGen) dispatches, built once and
/// shared by every generator a renderer makes.
///
/// **None of it depends on a [`DrawGenDesc`](super::DrawGenDesc)**: the bind-group layouts and
/// their pipeline layouts are fixed by the shaders' declarations, and every
/// pipeline is one fixed entry point and workgroup size of `clear_counters`,
/// `cull` or `draw_gen`. What differs between a camera's generator and a shadow
/// cascade's — buffers, bind groups, bucket tables, the mode — is the
/// generator's own. So one set serves them all, and building it once instead
/// of once per generator is the saving: measured cold on radv in 2026-10, a
/// set was about 13 ms of driver compile.
///
/// **Shared by reference count.** [`DrawGen::new`](super::DrawGen::new) keeps an [`Arc`] of it and
/// [`DrawGen::destroy`](super::DrawGen::destroy) gives that back through [`release`](Self::release),
/// which destroys the set only when it was the last reference — so it cannot be
/// destroyed while a generator still dispatches it, nor twice.
///
/// **Dropping an [`Arc`] of it is not releasing it.** The handles are the
/// device's, not Rust's: a holder whose `Arc` is dropped without
/// [`release`](Self::release) leaks every layout and pipeline in the set if it
/// was the last holder, exactly as a [`DrawGen`](super::DrawGen) dropped without `destroy`
/// leaks its buffers.
#[derive(Debug)]
pub struct DrawGenPipelines {
    pub(super) clear_layout: BindGroupLayoutHandle,
    pub(super) clear_pipeline_layout: PipelineLayoutHandle,
    pub(super) clear_pipeline: ComputePipelineHandle,
    pub(super) cull_layout: BindGroupLayoutHandle,
    pub(super) cull_pipeline_layout: PipelineLayoutHandle,
    pub(super) cull_pipeline: ComputePipelineHandle,
    pub(super) gen_layout: BindGroupLayoutHandle,
    pub(super) gen_pipeline_layout: PipelineLayoutHandle,
    /// `draw_gen.slang`'s entry points, in the order the `draw-args` pass
    /// dispatches them: route and count, prefix-sum the counts into starts,
    /// scatter. One layout serves them all.
    pub(super) bin_pipeline: ComputePipelineHandle,
    pub(super) starts_pipeline: ComputePipelineHandle,
    pub(super) scatter_pipeline: ComputePipelineHandle,
    /// The occlusion entry points, where the set was built with them.
    pub(super) occlusion: Option<OcclusionPipelines>,
}

impl DrawGenPipelines {
    /// Builds every layout and pipeline a generator dispatches — with the
    /// occlusion phases' too where `occlusion` is set, which a
    /// [`DrawMode::Occlusion`](crcbl_shaders::draw_gen::DrawMode::Occlusion) generator needs.
    ///
    /// The pipelines compile side by side where the device allows it, with
    /// `service` called between rounds of them — see
    /// [`ForwardRenderer::with_scene_serviced`](crate::ForwardRenderer::with_scene_serviced).
    ///
    /// # Errors
    ///
    /// [`HalError`] from any seam call. A failure part-way through releases
    /// everything already created.
    pub fn new(
        device: &dyn Device,
        occlusion: bool,
        service: &mut dyn FnMut(),
    ) -> Result<Arc<Self>, HalError> {
        let mut rollback = Rollback::default();
        match Self::build(device, occlusion, service, &mut rollback) {
            Ok(built) => {
                rollback.disarm();
                Ok(Arc::new(built))
            }
            Err(error) => {
                rollback.run(device);
                Err(error)
            }
        }
    }

    /// Gives back one reference, destroying the set if it was the last.
    ///
    /// Every holder — each [`DrawGen`](super::DrawGen) through its [`destroy`](super::DrawGen::destroy),
    /// and whoever built the set — calls this once, in any order, and the set
    /// is destroyed exactly once, after its last user. The device must be idle
    /// by then, as for any other `destroy`.
    ///
    /// **Every holder must call it**: an `Arc` that is dropped instead takes
    /// its count down without destroying anything, so if that was the last
    /// reference the set's layouts and pipelines leak.
    pub fn release(pipelines: Arc<Self>, device: &dyn Device) {
        if let Some(pipelines) = Arc::into_inner(pipelines) {
            pipelines.destroy(device);
        }
    }

    /// Whether this set carries the occlusion phases' pipelines.
    #[must_use]
    pub const fn has_occlusion(&self) -> bool {
        self.occlusion.is_some()
    }

    fn build(
        device: &dyn Device,
        occlusion: bool,
        service: &mut dyn FnMut(),
        rollback: &mut Rollback,
    ) -> Result<Self, HalError> {
        let (clear_layout, clear_pipeline_layout) = Self::build_clear_layouts(device, rollback)?;
        let (cull_layout, cull_pipeline_layout) = Self::build_cull_layouts(device, rollback)?;
        let (gen_layout, gen_pipeline_layout) = Self::build_gen_layouts(device, rollback)?;
        let PassPipelines {
            clear_pipeline,
            cull_pipeline,
            bin_pipeline,
            starts_pipeline,
            scatter_pipeline,
        } = Self::build_pipelines(
            device,
            service,
            rollback,
            clear_pipeline_layout,
            cull_pipeline_layout,
            gen_pipeline_layout,
        )?;

        // --- the occlusion phases, where they were asked for ---
        let occlusion = if occlusion {
            Some(Self::build_occlusion(
                device,
                rollback,
                cull_layout,
                gen_pipeline_layout,
                service,
            )?)
        } else {
            None
        };

        Ok(Self {
            clear_layout,
            clear_pipeline_layout,
            clear_pipeline,
            cull_layout,
            cull_pipeline_layout,
            cull_pipeline,
            gen_layout,
            gen_pipeline_layout,
            bin_pipeline,
            starts_pipeline,
            scatter_pipeline,
            occlusion,
        })
    }

    /// Builds the clearing pass's bind-group layout and its pipeline layout.
    fn build_clear_layouts(
        device: &dyn Device,
        rollback: &mut Rollback,
    ) -> Result<(BindGroupLayoutHandle, PipelineLayoutHandle), HalError> {
        // --- the clearing pass ---
        let clear_entries = [
            uniform(0, ShaderStages::COMPUTE, false),
            storage(1, ShaderStages::COMPUTE, false, UINT_STRIDE),
            storage(2, ShaderStages::COMPUTE, false, UINT_STRIDE),
            // The draw counts and the mesh-dispatch extents, one buffer.
            storage(3, ShaderStages::COMPUTE, false, UINT_STRIDE),
        ];
        let clear_desc = BindGroupLayoutDesc {
            label: Some("clear counters"),
            entries: &clear_entries,
        };
        check_portable_storage_buffers(clear_desc.label, &[&clear_desc])?;
        let clear_layout = device.create_bind_group_layout(&clear_desc)?;
        rollback.bind_group_layouts.push(clear_layout);
        let clear_pipeline_layout = device.create_pipeline_layout(&PipelineLayoutDesc {
            label: Some("clear counters"),
            bind_group_layouts: &[clear_layout],
            push_constants: None,
        })?;
        rollback.pipeline_layouts.push(clear_pipeline_layout);
        Ok((clear_layout, clear_pipeline_layout))
    }

    /// Builds the cull pass's bind-group layout and its pipeline layout.
    fn build_cull_layouts(
        device: &dyn Device,
        rollback: &mut Rollback,
    ) -> Result<(BindGroupLayoutHandle, PipelineLayoutHandle), HalError> {
        // --- the cull pass ---
        //
        // Binding order is `cull.slang`'s declaration order, which is a rule
        // rather than a convention: Slang's Metal target hands each resource the
        // next index in its own table, so a layout that renumbered them would
        // bind the frustum where the instance array goes. See
        // `crcbl_shaders`' declaration-order lint.
        let cull_entries = [
            uniform(0, ShaderStages::COMPUTE, false),
            // `StructuredBuffer` in the shader, so read-only here: the cull
            // pass decides what is visible and never edits an instance or a
            // mesh entry.
            storage(
                1,
                ShaderStages::COMPUTE,
                true,
                crcbl_shaders::mesh::INSTANCE_STRIDE as u32,
            ),
            storage(
                2,
                ShaderStages::COMPUTE,
                true,
                crcbl_shaders::mesh::MESH_ENTRY_STRIDE as u32,
            ),
            storage(3, ShaderStages::COMPUTE, false, UINT_STRIDE),
            storage(4, ShaderStages::COMPUTE, false, UINT_STRIDE),
        ];
        let cull_desc = BindGroupLayoutDesc {
            label: Some("cull"),
            entries: &cull_entries,
        };
        check_portable_storage_buffers(cull_desc.label, &[&cull_desc])?;
        let cull_layout = device.create_bind_group_layout(&cull_desc)?;
        rollback.bind_group_layouts.push(cull_layout);
        let cull_pipeline_layout = device.create_pipeline_layout(&PipelineLayoutDesc {
            label: Some("cull"),
            bind_group_layouts: &[cull_layout],
            push_constants: None,
        })?;
        rollback.pipeline_layouts.push(cull_pipeline_layout);
        Ok((cull_layout, cull_pipeline_layout))
    }

    /// Builds the draw-argument pass's bind-group layout and its pipeline
    /// layout.
    fn build_gen_layouts(
        device: &dyn Device,
        rollback: &mut Rollback,
    ) -> Result<(BindGroupLayoutHandle, PipelineLayoutHandle), HalError> {
        // --- the draw-argument pass ---
        //
        // **Eight storage bindings, which is every one a WebGPU device
        // guarantees.** There is no headroom here: a ninth is a pass that cannot
        // be created in a browser at the default limits or on SwiftShader, which
        // is what a CI runner without a GPU has. `check_portable_storage_buffers`
        // below is what turns a ninth into a failure here rather than into a
        // pipeline-layout refusal on somebody else's device.
        let gen_entries = [
            uniform(0, ShaderStages::COMPUTE, false),
            // The instance array and the mesh table, read only.
            storage(
                1,
                ShaderStages::COMPUTE,
                true,
                crcbl_shaders::mesh::INSTANCE_STRIDE as u32,
            ),
            storage(
                2,
                ShaderStages::COMPUTE,
                true,
                crcbl_shaders::mesh::MESH_ENTRY_STRIDE as u32,
            ),
            // The culling statistics, read only: this pass clamps against the
            // survivor count and adds to nothing.
            storage(3, ShaderStages::COMPUTE, true, UINT_STRIDE),
            // Every host-written table in one buffer, read only: the bucket
            // table, the per-bucket cluster counts and topic 25's
            // three selection tables were all decided when a mesh became
            // resident.
            storage(4, ShaderStages::COMPUTE, true, UINT_STRIDE),
            // The survivor list, its routes, the per-bucket runs and their
            // starts. Writable, and read through the same descriptor — binding
            // one buffer read-only *and* writable in one group is a usage
            // conflict on WebGPU.
            storage(5, ShaderStages::COMPUTE, false, UINT_STRIDE),
            // The indirect arguments.
            storage(6, ShaderStages::COMPUTE, false, UINT_STRIDE),
            // The draw counts and the mesh-dispatch extents.
            storage(7, ShaderStages::COMPUTE, false, UINT_STRIDE),
            // The hysteresis state, read *and* written: this pass is the
            // only writer, and it reads the previous frame's answer out of
            // the same element it then overwrites.
            storage(8, ShaderStages::COMPUTE, false, UINT_STRIDE),
        ];
        let gen_desc = BindGroupLayoutDesc {
            label: Some("draw args"),
            entries: &gen_entries,
        };
        check_portable_storage_buffers(gen_desc.label, &[&gen_desc])?;
        let gen_layout = device.create_bind_group_layout(&gen_desc)?;
        rollback.bind_group_layouts.push(gen_layout);
        let gen_pipeline_layout = device.create_pipeline_layout(&PipelineLayoutDesc {
            label: Some("draw args"),
            bind_group_layouts: &[gen_layout],
            push_constants: None,
        })?;
        rollback.pipeline_layouts.push(gen_pipeline_layout);
        Ok((gen_layout, gen_pipeline_layout))
    }

    /// Compiles the clearing, cull and draw-argument pipelines as one batch.
    fn build_pipelines(
        device: &dyn Device,
        service: &mut dyn FnMut(),
        rollback: &mut Rollback,
        clear_pipeline_layout: PipelineLayoutHandle,
        cull_pipeline_layout: PipelineLayoutHandle,
        gen_pipeline_layout: PipelineLayoutHandle,
    ) -> Result<PassPipelines, HalError> {
        // --- the passes' pipelines, as one batch ---
        //
        // Every layout they need exists by now, so they compile side by side
        // where the device allows it — see [`pipeline_batch`]. Each result
        // is the rollback's before any error is propagated, so a refusal of one
        // releases the others.
        //
        // `cull` is named rather than resolved: `cull.slang` has an entry point
        // per occlusion phase beside this one. `bin`, `starts` and `scatter`
        // are three entry points of one module over one layout, which is why
        // they are `compute_pipeline_entry` too: the route, the prefix sum and
        // the scatter share the bucket table's accessors and shaders here have
        // no `#include`.
        let draw_args = |label, entry_point, workgroup_size| {
            compute_pipeline_entry(
                device,
                label,
                &DRAW_GEN,
                entry_point,
                gen_pipeline_layout,
                workgroup_size,
            )
        };
        let results = pipeline_batch::create(
            device,
            service,
            [
                &|| {
                    compute_pipeline(
                        device,
                        "clear counters",
                        &CLEAR_COUNTERS,
                        clear_pipeline_layout,
                        clear_counters::WORKGROUP_SIZE,
                    )
                },
                &|| {
                    compute_pipeline_entry(
                        device,
                        "cull",
                        &CULL,
                        "computeMain",
                        cull_pipeline_layout,
                        cull_shader::WORKGROUP_SIZE,
                    )
                },
                &|| draw_args("draw args bin", "binMain", draw_gen::WORKGROUP_SIZE),
                // One workgroup for the whole prefix sum, dispatched once by
                // `record_passes`: its invocations split the table into chunks
                // and scan the chunk totals in workgroup memory.
                &|| {
                    draw_args(
                        "draw args starts",
                        "startsMain",
                        draw_gen::STARTS_WORKGROUP_SIZE,
                    )
                },
                &|| draw_args("draw args scatter", "scatterMain", draw_gen::WORKGROUP_SIZE),
            ],
        );
        rollback.pipelines.extend(results.iter().flatten().copied());
        let [
            clear_pipeline,
            cull_pipeline,
            bin_pipeline,
            starts_pipeline,
            scatter_pipeline,
        ] = results;
        let clear_pipeline = clear_pipeline?;
        let cull_pipeline = cull_pipeline?;
        let bin_pipeline = bin_pipeline?;
        let starts_pipeline = starts_pipeline?;
        let scatter_pipeline = scatter_pipeline?;

        Ok(PassPipelines {
            clear_pipeline,
            cull_pipeline,
            bin_pipeline,
            starts_pipeline,
            scatter_pipeline,
        })
    }

    /// The pipelines only an occlusion generator uses: `cull.slang`'s two phases
    /// over the cull's set 0 and the pyramid's set 1, and `draw_gen.slang`'s late
    /// scatter and finish over the draw-argument layout.
    fn build_occlusion(
        device: &dyn Device,
        rollback: &mut Rollback,
        cull_layout: BindGroupLayoutHandle,
        gen_pipeline_layout: PipelineLayoutHandle,
        service: &mut dyn FnMut(),
    ) -> Result<OcclusionPipelines, HalError> {
        // One depth texture per level, in `cull.slang`'s declaration order —
        // which is the order Slang's Metal target hands out texture indices in.
        let entries: Vec<BindGroupLayoutEntry> = (0..cull_shader::OCCLUSION_MAX_LEVELS)
            .map(|binding| BindGroupLayoutEntry {
                binding,
                visibility: ShaderStages::COMPUTE,
                kind: BindingKind::SampledImage {
                    view_type: ImageViewType::D2,
                    // `Depth`, on `crate::hiz`'s terms: `DepthTexture2D` in the
                    // shader, read with `Load` and never through a sampler.
                    sample_type: SampleType::Depth,
                },
                count: 1,
                flags: BindingFlags::empty(),
            })
            .collect();
        let pyramid_desc = BindGroupLayoutDesc {
            label: Some("occlusion pyramid"),
            entries: &entries,
        };
        check_portable_storage_buffers(pyramid_desc.label, &[&pyramid_desc])?;
        let pyramid_layout = device.create_bind_group_layout(&pyramid_desc)?;
        rollback.bind_group_layouts.push(pyramid_layout);
        let cull_pipeline_layout = device.create_pipeline_layout(&PipelineLayoutDesc {
            label: Some("occlusion cull"),
            bind_group_layouts: &[cull_layout, pyramid_layout],
            push_constants: None,
        })?;
        rollback.pipeline_layouts.push(cull_pipeline_layout);
        // One batch, on the terms `build` gives for its own.
        let entry = |label, shader, entry_point, layout, workgroup_size| {
            compute_pipeline_entry(device, label, shader, entry_point, layout, workgroup_size)
        };
        let cull = cull_shader::WORKGROUP_SIZE;
        let results = pipeline_batch::create(
            device,
            service,
            [
                &|| {
                    entry(
                        "occlusion early cull",
                        &CULL,
                        "occlusionMain",
                        cull_pipeline_layout,
                        cull,
                    )
                },
                &|| {
                    entry(
                        "occlusion late cull",
                        &CULL,
                        "lateMain",
                        cull_pipeline_layout,
                        cull,
                    )
                },
                &|| {
                    entry(
                        "draw args late scatter",
                        &DRAW_GEN,
                        "lateScatterMain",
                        gen_pipeline_layout,
                        draw_gen::WORKGROUP_SIZE,
                    )
                },
                // One workgroup, on `startsMain`'s terms: its invocations split
                // the buckets into chunks and scan the two closed regions' task
                // chunks in workgroup memory.
                &|| {
                    entry(
                        "draw args late finish",
                        &DRAW_GEN,
                        "lateFinishMain",
                        gen_pipeline_layout,
                        draw_gen::STARTS_WORKGROUP_SIZE,
                    )
                },
            ],
        );
        rollback.pipelines.extend(results.iter().flatten().copied());
        let [early, late, late_scatter, late_finish] = results;
        let (early, late, late_scatter, late_finish) = (early?, late?, late_scatter?, late_finish?);
        Ok(OcclusionPipelines {
            pyramid_layout,
            cull_pipeline_layout,
            early,
            late,
            late_scatter,
            late_finish,
        })
    }

    /// Releases everything, in dependency order. Only [`release`](Self::release)
    /// calls it, for the last reference.
    fn destroy(self, device: &dyn Device) {
        if let Some(occlusion) = self.occlusion {
            for pipeline in [
                occlusion.early,
                occlusion.late,
                occlusion.late_scatter,
                occlusion.late_finish,
            ] {
                device.destroy_compute_pipeline(pipeline);
            }
            device.destroy_pipeline_layout(occlusion.cull_pipeline_layout);
            device.destroy_bind_group_layout(occlusion.pyramid_layout);
        }
        device.destroy_compute_pipeline(self.scatter_pipeline);
        device.destroy_compute_pipeline(self.starts_pipeline);
        device.destroy_compute_pipeline(self.bin_pipeline);
        device.destroy_pipeline_layout(self.gen_pipeline_layout);
        device.destroy_compute_pipeline(self.cull_pipeline);
        device.destroy_pipeline_layout(self.cull_pipeline_layout);
        device.destroy_compute_pipeline(self.clear_pipeline);
        device.destroy_pipeline_layout(self.clear_pipeline_layout);
        device.destroy_bind_group_layout(self.gen_layout);
        device.destroy_bind_group_layout(self.cull_layout);
        device.destroy_bind_group_layout(self.clear_layout);
    }
}
