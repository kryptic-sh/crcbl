//! Teardown of the renderer and the rollback ledger a partly-built one gives back.

use super::*;

/// What a partly-built [`ForwardRenderer`] has to give back.
///
/// `new` creates a dozen objects with `?` between them, and the seam's
/// `destroy_*` is explicit — so a failure half way through used to leak
/// everything created before it. The recorder's leak assertions cover the happy
/// path; this covers the other one.
#[derive(Debug, Default)]
pub(super) struct Rollback {
    pub(super) buffers: Vec<BufferHandle>,
    pub(super) bind_groups: Vec<BindGroupHandle>,
    pub(super) bind_group_layouts: Vec<BindGroupLayoutHandle>,
    pub(super) pipeline_layouts: Vec<PipelineLayoutHandle>,
    pub(super) pipelines: Vec<GraphicsPipelineHandle>,
    pub(super) samplers: Vec<SamplerHandle>,
    /// The shadow atlas and its placeholder, which are created here rather than
    /// uploaded — so unlike [`Rollback::textures`] they are a plain handle each,
    /// with their views beside them.
    pub(super) images: Vec<ImageHandle>,
    pub(super) image_views: Vec<ImageViewHandle>,
    /// Uploaded images, which own a view each and so cannot be rolled back as
    /// one list of handles.
    pub(super) textures: Vec<UploadedTexture>,
    /// The geometry pool, which owns two buffers, a semaphore and anything
    /// still staged — so it cannot be rolled back as a list of handles.
    pub(super) pool: Option<MeshPool>,
    /// The instance pool, which owns one buffer per frame in flight.
    pub(super) instances: Option<InstancePool>,
    /// The material table, which owns one buffer.
    pub(super) materials: Option<MaterialTable>,
    /// The irradiance probe table, which owns one buffer.
    pub(super) probes: Option<ProbeTable>,
    /// The irradiance probes' updater, which owns one pipeline,
    /// one layout and a ring of blocks — and only exists for a scene whose
    /// volume asked to be updated.
    pub(super) probe_gather: Option<ProbeGather>,
    /// A view's cull and draw-argument passes, while [`View::build`] — which
    /// keeps a rollback of this type of its own — is still building the rest of
    /// that view. Only a view's rollback holds this one; the renderer's keeps
    /// its shadow culls' in [`shadow_draws`](Self::shadow_draws). They
    /// own a ring of buffers and dispatch
    /// [`draw_pipelines`](Self::draw_pipelines), and clean themselves up on
    /// their own failure path, so this only carries one that was built.
    pub(super) draws: Option<DrawGen>,
    /// One more of the same per shadow-atlas tile — a `Vec` rather than an
    /// `Option`, because a failure part way through the tiles has to release the
    /// ones already built.
    pub(super) shadow_draws: Vec<DrawGen>,
    /// The draw-generation pipelines every generator shares, released after
    /// all of them — see [`ForwardRenderer::draw_pipelines`].
    pub(super) draw_pipelines: Option<Arc<DrawGenPipelines>>,
    /// The cluster buffers, which own three buffers and are built on the
    /// mesh-shader path alone.
    pub(super) clusters: Option<ClusterPool>,
    /// Topic 18's light list and froxel grid, which own a pipeline and a ring of
    /// three buffers — and which clean themselves up on their own failure path,
    /// so this only carries one that was built.
    pub(super) lights: Option<LightGrid>,
    /// Topic 03 §3.3's farthest-depth pyramid,
    /// which owns one pipeline, one layout and — once a frame culled — a chain
    /// of level images.
    pub(super) occlusion_pyramid: Option<OcclusionPyramid>,
    /// Topic 47's reflection march, which owns one
    /// pipeline, one layout and a ring of blocks.
    pub(super) ssr: Option<Ssr>,
    /// The march's layouts and pipelines while nothing else owns them — see
    /// [`SsrPipelines`]. In the renderer's rollback, from the mesh batch that
    /// compiled them until [`View::build`] takes them; in a view's, from
    /// [`View::build`]'s start — the set came from that batch or from
    /// [`ViewPipelines::new`] — until [`Ssr::new`] takes it.
    pub(super) ssr_pipelines: Option<SsrPipelines>,
    /// The froxel volume, which owns three
    /// pipelines, two layouts and two rings of buffers.
    pub(super) volumetric: Option<Volumetric>,
    /// The volume's layouts and pipelines, on [`Rollback::ssr_pipelines`]'
    /// terms.
    pub(super) volumetric_pipelines: Option<VolumetricPipelines>,
    /// Topic 43 §6's auto-exposure, which owns three
    /// pipelines, one layout and three rings of buffers.
    pub(super) exposure: Option<Exposure>,
    /// The background pass, which owns one pipeline, one layout and a ring of
    /// blocks and groups.
    pub(super) sky_pass: Option<SkyPass>,
    /// The camera, once [`View::build`] has made it whole — released as one,
    /// by [`View::destroy`].
    pub(super) primary: Option<View>,
}

impl Rollback {
    /// Releases everything, in the same dependency order as
    /// [`ForwardRenderer::destroy`].
    pub(super) fn run(self, device: &dyn Device) {
        if let Some(view) = self.primary {
            view.destroy(device);
        }
        for texture in self.textures {
            texture.destroy(device);
        }
        for handle in self.samplers {
            device.destroy_sampler(handle);
        }
        for handle in self.image_views {
            device.destroy_image_view(handle);
        }
        for handle in self.images {
            device.destroy_image(handle);
        }
        for handle in self.pipelines {
            device.destroy_graphics_pipeline(handle);
        }
        for handle in self.pipeline_layouts {
            device.destroy_pipeline_layout(handle);
        }
        for handle in self.bind_groups {
            device.destroy_bind_group(handle);
        }
        for handle in self.bind_group_layouts {
            device.destroy_bind_group_layout(handle);
        }
        for handle in self.buffers {
            device.destroy_buffer(handle);
        }
        if let Some(clusters) = self.clusters {
            clusters.destroy(device);
        }
        for draws in self.shadow_draws {
            draws.destroy(device);
        }
        if let Some(lights) = self.lights {
            lights.destroy(device);
        }
        if let Some(sky_pass) = self.sky_pass {
            sky_pass.destroy(device);
        }
        if let Some(exposure) = self.exposure {
            exposure.destroy(device);
        }
        if let Some(volumetric) = self.volumetric {
            volumetric.destroy(device);
        }
        if let Some(pipelines) = self.volumetric_pipelines {
            pipelines.destroy(device);
        }
        if let Some(ssr) = self.ssr {
            ssr.destroy(device);
        }
        if let Some(pipelines) = self.ssr_pipelines {
            pipelines.destroy(device);
        }
        if let Some(occlusion_pyramid) = self.occlusion_pyramid {
            occlusion_pyramid.destroy(device);
        }
        if let Some(draws) = self.draws {
            draws.destroy(device);
        }
        // After every generator — the camera's above and each shadow cull's —
        // although the reference count would hold it until the last of them
        // anyway.
        if let Some(pipelines) = self.draw_pipelines {
            DrawGenPipelines::release(pipelines, device);
        }
        // Before the table, because its bind groups name that table's rows.
        if let Some(gather) = self.probe_gather {
            gather.destroy(device);
        }
        if let Some(table) = self.probes {
            table.destroy(device);
        }
        if let Some(table) = self.materials {
            table.destroy(device);
        }
        if let Some(pool) = self.instances {
            pool.destroy(device);
        }
        if let Some(pool) = self.pool {
            pool.destroy(device);
        }
    }
}

impl ForwardRenderer {
    /// Releases everything, in dependency order. The device must be idle.
    ///
    /// The start-up uploads are waited for first all the same: a renderer
    /// destroyed before any frame has a build batch nothing else has waited
    /// for, and its copies write the placeholders and fills released below.
    pub fn destroy(mut self, device: &dyn Device) {
        self.wait_for_uploads(device, "destroy");
        if let Some(stats) = self.cull_stats {
            stats.destroy(device);
        }
        // The cameras first: their groups name the scene's buffers, pages and
        // atlas below, and they own nothing the scene's groups name.
        for view in self.views.into_iter().flatten() {
            view.destroy(device);
        }
        self.primary.destroy(device);
        // After every view, whose grass and water groups name these buffers.
        self.grass.destroy(device);
        self.water.destroy(device);
        device.destroy_sampler(self.sampler);
        device.destroy_graphics_pipeline(self.tonemap_pipeline);
        device.destroy_pipeline_layout(self.tonemap_pipeline_layout);
        device.destroy_bind_group_layout(self.tonemap_layout);

        let depth_and_rsm = [
            Some(self.shadow.shadow_pipeline),
            self.depth_masked_pipeline,
            self.shadow.rsm_pipeline,
        ];
        for pipeline in depth_and_rsm
            .into_iter()
            .flatten()
            .flat_map(SidedPipelines::handles)
        {
            device.destroy_graphics_pipeline(pipeline);
        }
        device.destroy_graphics_pipeline(self.shadow.shadow_clear_pipeline);
        for groups in self.shadow.shadow_groups {
            for group in groups {
                device.destroy_bind_group(group);
            }
        }
        for buffers in self.shadow.shadow_uniforms {
            for buffer in buffers {
                device.destroy_buffer(buffer);
            }
        }
        for buffers in self.shadow.shadow_selection {
            for buffer in buffers {
                device.destroy_buffer(buffer);
            }
        }
        for draws in self.shadow.shadow_draws {
            draws.destroy(device);
        }
        // After every generator: the cameras' above and the shadow culls'.
        DrawGenPipelines::release(self.draw_pipelines, device);
        device.destroy_sampler(self.shadow.shadow_sampler);
        device.destroy_image_view(self.shadow.shadow_atlas_view);
        device.destroy_image(self.shadow.shadow_atlas);
        device.destroy_image_view(self.shadow.shadow_placeholder_view);
        device.destroy_image(self.shadow.shadow_placeholder);

        if let Some(grid) = self.ground_grid {
            grid.destroy(device);
        }
        // Nothing to release on a renderer nobody drew a segment through — see
        // [`crate::debug_draw`], whose pipeline is built on first use.
        self.debug_draw.destroy(device);
        if let Some(atlas_viewer) = self.atlas_viewer {
            atlas_viewer.destroy(device);
        }
        self.ambient_occlusion_placeholder.destroy(device);
        self.contact_shadow_placeholder.destroy(device);
        self.probe_visibility_placeholder.destroy(device);
        if let Some(captured) = self.probe_visibility {
            captured.destroy(device);
        }
        self.specular_dfg.destroy(device);
        self.ltc_table.destroy(device);
        self.sky_prefilter.destroy(device);
        self.normal_page.destroy(device);
        self.mro_page.destroy(device);
        self.emissive_page.destroy(device);

        // The wireframe pair is released here and nowhere else —
        // `set_wireframe(.., false)` deliberately is not, because this call is
        // the one that requires an idle device.
        let colour = [Some(self.mesh_pipeline), self.wireframe_pipeline];
        for pipeline in colour
            .into_iter()
            .flatten()
            .flat_map(SidedPipelines::handles)
        {
            device.destroy_graphics_pipeline(pipeline);
        }
        device.destroy_pipeline_layout(self.mesh_pipeline_layout);
        device.destroy_bind_group_layout(self.mesh_layout);
        self.base_color_page.destroy(device);
        device.destroy_sampler(self.base_color_sampler);
        for retired in self.retired_pages {
            retired.destroy(device);
        }
        device.destroy_buffer(self.draw_constants);
        if let Some(clusters) = self.clusters {
            clusters.destroy(device);
        }
        // Before the probe table, because its bind groups name that table's
        // rows — the same ordering the light grid is under above.
        if let Some(gather) = self.probe_gather {
            gather.destroy(device);
        }
        self.probes.destroy(device);
        self.materials.destroy(device);
        self.instances.destroy(device);
        self.pool.destroy(device);
    }
}
