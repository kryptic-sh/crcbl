//! Beginning a view's frame: the description that call hands every view,
//! and the per-frame blocks it writes.

use super::*;
use crate::draw_gen::OcclusionFrame;

/// What the frame [`View::begin_frame`] opens already knows, handed to every
/// view it begins.
///
/// Copies and borrows of the renderer's own fields, assembled once per view by
/// [`ForwardRenderer`] so a view's blocks are written from exactly the numbers
/// the primary camera's were.
pub(in crate::forward) struct ViewFrame<'a> {
    /// The frame-in-flight slot every block is written into.
    pub(in crate::forward) slot: usize,
    /// [`ForwardRenderer::frame_serial`] for the frame being opened.
    pub(in crate::forward) serial: u64,
    /// The target's aspect, and the internal extent the frame is drawn at.
    pub(in crate::forward) aspect: f32,
    pub(in crate::forward) extent: (u32, u32),
    /// The target's own extent: where it differs from
    /// [`extent`](Self::extent) the frame ends in the upscale, on
    /// [`View::add_passes`]' terms.
    pub(in crate::forward) target_extent: (u32, u32),
    /// The frame's resolved effects, before this view's own mask.
    pub(in crate::forward) effects: RenderEffects,
    /// Every element the instance pool has handed out — see
    /// [`InstancePool::slot_count`].
    pub(in crate::forward) instance_count: u32,
    /// The eye detail is selected from.
    pub(in crate::forward) selection_eye: Vec3,
    pub(in crate::forward) lod_error_budget: f32,
    pub(in crate::forward) lod_hold_ratio: f32,
    /// The sun, the light rows and the shadow matrices the frame fitted.
    pub(in crate::forward) scene: &'a FrameScene,
    /// Whether the frame draws any body of water, which builds the water
    /// passes on the first frame that does — see [`View::build_content`].
    pub(in crate::forward) water: bool,
    /// What the frame's grass field holds, for the generation block this view
    /// writes — see [`crate::grass`].
    pub(in crate::forward) grass: Option<crate::grass::GrassFrame>,
    /// The wind's block, as the renderer was last handed it.
    pub(in crate::forward) wind: crcbl_shaders::wind::WindParams,
    pub(in crate::forward) fog: Fog,
    pub(in crate::forward) probe_volume: crcbl_shaders::probe::ProbeVolume,
    pub(in crate::forward) attribute_base: u32,
    /// The frame's sky, resolved once — see `ForwardRenderer::refresh_sky_view`.
    pub(in crate::forward) gradient: crcbl_shaders::sky::SkyGradient,
    pub(in crate::forward) sky_irradiance: crcbl_shaders::probe::GpuProbe,
    pub(in crate::forward) debug_view_lane: f32,
    pub(in crate::forward) exposure: f32,
    pub(in crate::forward) exposure_adaptation: Option<ExposureAdaptation>,
    pub(in crate::forward) tonemap_curve: tonemap::TonemapCurve,
    /// The occlusion and small-feature culls this frame asks for — see
    /// [`ForwardRenderer::occlusion_culling`], resolved against the frame.
    pub(in crate::forward) occlusion: OcclusionCulling,
}

/// What [`View::begin_frame`] resolved before the per-frame blocks are
/// written.
struct FrameBegin<'a, 'f, 's> {
    device: &'a dyn Device,
    camera: &'a Camera,
    frame: &'a ViewFrame<'f>,
    sky_view: Option<&'s PresentedSky>,
    slot: usize,
    extent: (u32, u32),
    view_projection: Mat4,
    effects: RenderEffects,
    previous_view_projection: Option<Mat4>,
}

/// The view's lighting, resolved once for every block a frame writes.
struct FrameLighting<'s> {
    light: DirectionalLight,
    probe_volume: crcbl_shaders::probe::ProbeVolume,
    sky: crcbl_shaders::probe::GpuProbe,
    fog: Fog,
    atlas_rects: [[f32; 4]; shadow::TILES],
    reflected: crcbl_shaders::sky::SkyGradient,
    reflected_air: Option<&'s PresentedSky>,
}

impl View {
    /// Writes every per-frame block this view reads, for `camera`, into the
    /// slot `frame` names — the camera's half of
    /// [`ForwardRenderer::begin_frame`].
    ///
    /// Returns the frame block it wrote, which the shadow views of the primary
    /// camera are spread from.
    ///
    /// # Errors
    ///
    /// [`HalError`] if any of the view's blocks could not be written.
    pub(in crate::forward) fn begin_frame(
        &mut self,
        device: &dyn Device,
        camera: &Camera,
        frame: &ViewFrame<'_>,
        sky_view: Option<&PresentedSky>,
    ) -> Result<mesh::FrameUniforms, HalError> {
        let slot = frame.slot;
        let extent = frame.extent;
        // Read before this call advances it below: the first occlusion phase
        // reprojects through the matrix the pyramid it reads was drawn with.
        let previous_view_projection = self.previous_view_projection;
        // One matrix, used twice. Recomputing it for the frustum below would be
        // two chances to pass a different aspect ratio, and the failure that
        // produces — geometry culled against a camera the frame does not draw
        // with — is invisible until something at the edge of the screen
        // disappears.
        let view_projection = camera.view_projection(frame.aspect);
        // What this frame draws here, frozen for the reason the frame's own
        // effects are: this call and the passes have to agree.
        let effects = Self::drawn_effects(frame.effects, self.effects, self.lighting);
        let begin = FrameBegin {
            device,
            camera,
            frame,
            sky_view,
            slot,
            extent,
            view_projection,
            effects,
            previous_view_projection,
        };
        let lighting = self.begin_frame_lights(&begin)?;
        let uniforms = self.write_frame_uniforms(&begin, &lighting)?;
        self.write_screen_pass_blocks(&begin, &lighting)?;
        self.write_content_blocks(&begin, &lighting)?;
        self.write_post_pass_blocks(device, slot, extent)?;
        self.begin_frame_cull(&begin)?;
        Ok(uniforms)
    }

    /// Builds the passes the frame asks for, freezes its effects and extents,
    /// resolves its lighting and fills the light grid and froxel volume.
    fn begin_frame_lights<'p>(
        &mut self,
        begin: &FrameBegin<'_, '_, 'p>,
    ) -> Result<FrameLighting<'p>, HalError> {
        let device = begin.device;
        let camera = begin.camera;
        let frame = begin.frame;
        let slot = begin.slot;
        let extent = begin.extent;
        let view_projection = begin.view_projection;
        let effects = begin.effects;
        let scene = frame.scene;
        // Every pass that set records and this view has not built yet, built
        // before any block below is written — see [`View::build_passes`]. Frozen
        // only once they exist, so a failed build leaves no frame asking for a
        // pass that is not there.
        self.build_passes(device, effects, extent != frame.target_extent, &mut || {})?;
        // The occlusion filters without the bent direction, on the first frame
        // no gather writes one — see `Ssao::prepare`. Here and not in the build,
        // so a renderer's construction does not depend on the console.
        if let Some(pass) = self
            .ssao
            .as_mut()
            .filter(|_| effects.contains(RenderEffects::AMBIENT_OCCLUSION))
        {
            let wanted = !crate::ssao::writes_bent(
                crate::ssao::technique(),
                crate::ssao::bent_normals(),
                crate::ssao::split_at().is_some(),
            );
            pass.prepare(device, ForwardRenderer::build_fullscreen, wanted)?;
        }
        // And the water and grass passes for the bodies and field this frame
        // draws, on the same terms — see [`View::build_content`].
        self.build_content(device, frame.water, frame.grass.is_some(), &mut || {})?;
        self.frame_effects = effects;
        self.frame_extent = extent;
        self.frame_target_extent = frame.target_extent;
        // What lights this view: the frame's sun, rows, probes, sky, fog and
        // shadow maps, or the one constant light its description fixed and
        // nothing of the frame's. Resolved once here so every block below reads
        // the same answer — a sun taken from one and a fill from the other
        // would be a view lit by half of each.
        //
        // **A fixed view's atlas rectangles are all empty**, which is how its
        // key light goes unshadowed with no shader of its own: every sampler of
        // the atlas answers lit for an empty rectangle before it reads a texel
        // (`mesh.slang`'s `atlas_rect_is_empty`), and the key is the view's only
        // row, so nothing else could name a tile.
        //
        // **A fixed view's environment is the sky its reflections see**, and
        // only its reflections: the gradient the march falls back to, with all
        // three bands the one radiance and no atmosphere, while the frame
        // block's L1 sky — the diffuse half — stays zero, so the fill is the
        // whole diffuse ambient. A uniform gradient is that radiance along
        // every direction and, to rounding, under every lobe the march
        // prefilters. The background pass keeps the frame's gradient: the
        // view's background is [`ViewDesc::background`]'s, not its lighting's.
        let key_row;
        let (light, rows, probe_volume, sky, fog, atlas_rects, reflected, reflected_air) =
            match self.lighting {
                ViewLighting::Scene => (
                    scene.light,
                    &scene.rows[..],
                    frame.probe_volume,
                    frame.sky_irradiance,
                    frame.fog,
                    scene.atlas_rects,
                    frame.gradient,
                    begin.sky_view,
                ),
                ViewLighting::Fixed { key, environment } => {
                    key_row = [sun_row(&key)];
                    let band = environment.to_array();
                    (
                        key,
                        &key_row[..],
                        crcbl_shaders::probe::ProbeVolume::default(),
                        crcbl_shaders::probe::GpuProbe::ZERO,
                        Fog::NONE,
                        [[0.0; 4]; shadow::TILES],
                        crcbl_shaders::sky::SkyGradient {
                            zenith: band,
                            horizon: band,
                            ground: band,
                        },
                        None,
                    )
                }
            };
        self.begun = frame.serial;
        // The same matrix again for the ground grid, whose pass `add_passes`
        // records and which has no camera to ask.
        self.camera_view_proj = view_projection;
        // Topic 25's two selection numbers, from this frame's
        // viewport and this frame's camera. An orthographic projection has no
        // distance falloff for the metric to divide by, so it selects under a
        // budget nothing satisfies and draws the base level whole — see
        // [`LOD_BUDGET_NONE`].
        let lod_scale = camera.projection.pixels_per_unit(extent.1 as f32);
        let lod_budget = if camera.projection.is_orthographic() {
            LOD_BUDGET_NONE
        } else {
            frame.lod_error_budget
        };
        self.lod_params = [lod_scale, lod_budget, lod_budget * frame.lod_hold_ratio];

        // The grid this frame's viewport and camera get. An orthographic camera
        // has no view depth to slice by — its `clip.w` is 1 everywhere — so it
        // runs with one slice, which `light_cluster.slang` builds a different
        // way rather than pretending it is a perspective frustum.
        let perspective = !camera.projection.is_orthographic();
        self.grid = Grid::for_frame(extent, perspective, self.lights.froxel_capacity());
        self.lights.begin_frame(
            device,
            slot,
            rows,
            self.grid,
            FrameView {
                extent,
                view_projection,
                eye: camera.eye,
                perspective,
            },
        )?;
        // The froxel volume's block: the same grid, the same camera and the
        // medium. **The same `Grid` value the clustering pass was just given**,
        // not a second `Grid::for_frame` — the composite converts a pixel to a
        // froxel index with these numbers, and two grids would have it read a
        // column built for somewhere else.
        //
        // Written whether or not this frame adds the passes, on every other
        // block's terms: one written only on the frames that draw is stale on
        // the frame a caller first switches the effect on.
        self.volumetric.begin_frame(
            device,
            slot,
            self.grid,
            FrameView {
                extent,
                view_projection,
                eye: camera.eye,
                perspective,
            },
            Medium {
                fog: frame.fog,
                sun: &scene.light,
                cascades: &scene.cascades,
                light_view_proj: &scene.light_view_proj,
                atlas_rects: &scene.atlas_rects,
                local: self.frame_effects.contains(RenderEffects::VOLUMETRIC_FOG),
                // The air follows the view's lighting, as the reflected sky
                // does: a fixed view is lit by nothing of the frame's, and the
                // atmosphere is the frame's.
                aerial: reflected_air.map(|presented| presented.view.sun_direction()),
            },
        )?;
        self.frame_aerial = reflected_air.is_some();
        self.frame_ssr_extent = crate::ssr::march_extent(extent, crate::ssr::resolution_scale());

        Ok(FrameLighting {
            light,
            probe_volume,
            sky,
            fog,
            atlas_rects,
            reflected,
            reflected_air,
        })
    }

    /// Writes the frame block, the auto-exposure ring and the tonemap block.
    fn write_frame_uniforms(
        &mut self,
        begin: &FrameBegin<'_, '_, '_>,
        lighting: &FrameLighting<'_>,
    ) -> Result<mesh::FrameUniforms, HalError> {
        let device = begin.device;
        let camera = begin.camera;
        let frame = begin.frame;
        let slot = begin.slot;
        let extent = begin.extent;
        let view_projection = begin.view_projection;
        let scene = frame.scene;
        let light = lighting.light;
        let probe_volume = lighting.probe_volume;
        let sky = lighting.sky;
        let fog = lighting.fog;
        let atlas_rects = lighting.atlas_rects;
        let uniforms = mesh::FrameUniforms {
            view_proj: view_projection.to_cols_array(),
            camera_position: camera.eye.extend(1.0).to_array(),
            // The ambient's `w` is the normals view's switch — see
            // `set_normals_view` and the constants it names. A renderer nobody
            // has called that on writes the `0.0` this line has always written,
            // which is what makes every golden image untouched by the feature.
            ambient: light.ambient.extend(frame.debug_view_lane).to_array(),
            // **The frame's cascades, whichever camera this is.** They were
            // fitted to the primary camera and drawn once; a secondary view
            // samples the same maps through the same matrices, which is
            // `docs/plan/first-person-rendering.md`'s "shadow maps reused".
            shadow_view_proj: scene.shadow_view_proj,
            cascade_far: scene.cascades.far,
            shadow_params: Cascades::params(),
            cluster_grid: self.grid.to_frame_block(),
            light_view_proj: scene.light_view_proj,
            // The scene's grid, unchanged since `with_scene` read it: the
            // probes are static and nothing here varies them per frame. A
            // description with no probes leaves the default, which evaluates to
            // exactly zero in the shader.
            probes: probe_volume,
            // The very numbers the draw-argument pass selected under, carried
            // into the geometry stage so the screen-error heatmap shades by the
            // metric the cut was chosen with rather than by a second derivation
            // of it. `w` is padding — the block's rows are sixteen bytes wide
            // whatever is in them.
            lod_params: [
                self.lod_params[0],
                self.lod_params[1],
                self.lod_params[2],
                0.0,
            ],
            // `w` is padding on both rows — the block's rows are sixteen bytes
            // wide whatever is in them. A renderer nobody called `set_fog` on
            // writes a zero density here, which the fragment stage composites
            // as the identity.
            //
            // **Zeroed on a frame that runs the froxel volume**, which
            // integrates the same medium along the same rays: leaving it would
            // charge the air twice, once here and once in
            // `volumetric_composite.slang`, and the frame would be plausibly
            // over-fogged rather than wrong in a way anything reports. See
            // [`RenderEffects::VOLUMETRIC_FOG`].
            fog_params: [
                if self.frame_effects.contains(RenderEffects::VOLUMETRIC_FOG) {
                    0.0
                } else {
                    fog.density
                },
                fog.falloff,
                fog.reference_height,
                0.0,
            ],
            fog_color: fog.color.extend(0.0).to_array(),
            sky_sh_r: sky.sh_r,
            sky_sh_g: sky.sh_g,
            sky_sh_b: sky.sh_b,
            // **Last frame's camera, and this frame's on the first frame** —
            // see the field, which says why the fallback is this matrix rather
            // than the identity.
            previous_view_proj: self
                .previous_view_projection
                .unwrap_or(view_projection)
                .to_cols_array(),
            // Where the pool's attribute region begins, which is the one thing
            // about topic 43 §2's two streams that a
            // shader cannot derive: it is the pool's *capacity*, and a shader
            // has never been told that. Fixed for the life of the pool and
            // written every frame anyway, because this is the block that
            // carries it and there is no cheaper place. `yzw` are padding.
            vertex_pool: [frame.attribute_base, 0, 0, 0],
            // Where each atlas slot's map went, out of the allocator
            // `shadow::Selection::update` just spent — the *whole* of what the
            // sampling side knows about the atlas's shape, so a map is read
            // from the rectangle it was rendered into whatever size that was.
            // None at all on a fixed view — see `atlas_rects` above.
            shadow_atlas_rect: atlas_rects,
            // Which filter each side of the comparison seam samples through,
            // and where the seam falls — see `crate::split`, whose header
            // carries why a scene pass selects per pixel where a full-screen
            // effect records itself twice.
            //
            // **The column comes from `split::halves`' left rectangle** rather
            // than from a second multiplication here, so the seam module stays
            // the one place a fraction becomes a column: a frame comparing
            // nothing carries the console's own filter in both lanes and a zero
            // column, which is a row of zeroes at the default and therefore the
            // frame every golden was blessed as.
            shadow_filter: {
                let near = shadow::filter().mode();
                let seam = shadow::split_at().and_then(|at| crate::split::halves(extent, at));
                let (far, column) = seam.map_or((near, 0), |(left, _)| {
                    (shadow::shipped_filter().mode(), left.width)
                });
                [near, far, column, 0]
            },
        };
        // Advanced here, between writing the block that reads it and anything
        // else that could look at it: this runs exactly once per
        // `InstancePool::rotate` for a view that is drawn every frame, so the
        // camera's history moves on the same frame boundary the instances' does.
        // See the field.
        self.previous_view_projection = Some(view_projection);
        device.write_buffer(self.uniforms[slot], 0, &uniforms.to_bytes())?;

        // The extent auto-exposure bins, which is the internal one — the
        // histogram reads the scene target, not the caller's window.
        //
        // Written whether or not this frame adds the passes, on every other
        // block's terms: one written only on the frames that measure is stale on
        // the frame a caller first switches the effect on.
        self.auto_exposure
            .begin_frame(device, slot, extent, frame.exposure_adaptation)?;

        // The tonemap's one number, written here rather than in `add_passes` for
        // every other block's reason: a pass body runs at execute time, and the
        // buffer it reads has to have been written before the frame was
        // submitted.
        device.write_buffer(
            self.tonemap_uniforms[slot],
            0,
            &tonemap::TonemapParams {
                exposure: frame.exposure,
                // **Resolved rather than requested**, on `resolved_effects`'
                // terms: a readout view runs the clamp whatever the caller set,
                // because its pixels are data — see `resolved_tonemap_curve`.
                curve: frame.tonemap_curve,
                // **The switch, and it is this view's effects rather than the
                // caller's request**: a device that refused the effect draws the
                // frame with the number a caller set, and reading a buffer no
                // pass wrote would be reading whatever the last frame in this
                // slot left there.
                auto_exposure: self.frame_effects.contains(RenderEffects::AUTO_EXPOSURE),
                // The frame's coverage into the target's alpha on a transparent
                // view, and the opaque one every other view writes — see
                // [`ViewBackground::Transparent`].
                coverage_alpha: self.background.is_transparent(),
            }
            .to_bytes(),
        )?;
        Ok(uniforms)
    }

    /// Writes the occlusion, contact-shadow, reflection and sky blocks.
    fn write_screen_pass_blocks(
        &mut self,
        begin: &FrameBegin<'_, '_, '_>,
        lighting: &FrameLighting<'_>,
    ) -> Result<(), HalError> {
        let device = begin.device;
        let camera = begin.camera;
        let frame = begin.frame;
        let slot = begin.slot;
        let extent = begin.extent;
        let light = lighting.light;
        let probe_volume = lighting.probe_volume;
        let reflected = lighting.reflected;
        let reflected_air = lighting.reflected_air;
        let gradient = frame.gradient;
        let sky_view = begin.sky_view;
        // Topic 46's occlusion block. **The projection
        // alone, not the view-projection**: the occlusion integral asks what is
        // near a surface, and view space is where "near" is isotropic and the eye
        // is at the origin — a world-space reconstruction would put the camera
        // somewhere else every frame and the hemisphere would have to be rotated
        // into it for no gain.
        //
        // `inverse` here rather than a hand-derived unprojection: an infinite
        // reversed-Z perspective and a reversed orthographic box do not share a
        // closed form, and the two matrices this pass needs are then provably
        // each other's inverse rather than two derivations that agree today.
        let projection = camera.projection.matrix(frame.aspect);
        let inv_projection = projection.inverse();
        // Written on every frame the pass exists for, whether or not this one
        // adds it, on every other block's terms.
        if let Some(pass) = &mut self.ssao {
            pass.begin_frame(
                device,
                slot,
                ssao::SsaoParams {
                    inv_proj: inv_projection.to_cols_array(),
                    proj: projection.to_cols_array(),
                    // View → world, for the bent direction alone: the gather works
                    // in view space and its one output has to reach `mesh.slang`'s
                    // world-space ambient term. The same expression the reflection
                    // pass's block carries, a few lines below.
                    inv_view: camera.view().inverse().to_cols_array(),
                    radius: crate::ssao::radius(),
                    slices: crate::ssao::slice_count(),
                    intensity: crate::ssao::intensity(),
                    bent_normals: crate::ssao::bent_normals(),
                },
            )?;
        }
        // The contact march's block: the same two matrices, and the sun in view
        // space.
        //
        // **Rotated here rather than in the shader**, because the shader has no
        // view matrix and no world-space anything: it walks a view-space ray in
        // screen space, so the one rotation the frame needs happens once on the
        // host instead of once per covered pixel. `Mat4::transform_vector3`
        // takes the direction through the rotation and drops the translation,
        // which is what a direction wants.
        //
        // `normalize_or_zero` for `sun_row`'s reason: a caller may hand this a
        // zero direction, and the march reads a zero as "the sun is along the
        // view axis at every pixel" and reports lit — which is the frame a
        // scene with no sun should draw.
        let to_light = camera
            .view()
            .transform_vector3(light.direction.normalize_or_zero())
            .normalize_or_zero();
        if let Some(pass) = &self.contact_shadows {
            pass.begin_frame(
                device,
                slot,
                contact_shadows::ContactShadowParams {
                    inv_proj: inv_projection.to_cols_array(),
                    proj: projection.to_cols_array(),
                    to_light: to_light.to_array(),
                },
            )?;
        }
        // The reflection march's block: the same two matrices and nothing else.
        // Its own buffer rather than the pair's — see [`crate::ssr::Ssr`] — and
        // the same pair of `glam` values, so a march and an occlusion sample can
        // never be looking at two different cameras.
        self.ssr.begin_frame(
            device,
            slot,
            ssr::SsrParams {
                inv_proj: inv_projection.to_cols_array(),
                proj: projection.to_cols_array(),
                inv_view: camera.view().inverse().to_cols_array(),
                probe_volume,
                // How far up the pyramid the march may climb, which is the
                // pyramid this extent has — `add_passes` records the reduction
                // whenever it records the march, so the two never disagree. A
                // frame too small to halve gets zero, and the march walks the
                // prepass at full resolution.
                hiz_levels: crate::hiz::levels_for(extent),
                // The image the march writes, which `add_passes` creates at
                // this same frozen extent.
                march_extent: [self.frame_ssr_extent.0, self.frame_ssr_extent.1],
                // The gradient itself rather than the projection the frame
                // block carries: this pass wants the radiance along one
                // direction and `Sky::gradient` is what has it exactly. A
                // renderer nobody called `set_sky` on writes three zero rows,
                // which the march adds to its probe fallback and changes
                // nothing. A fixed view's is its environment — see `reflected`
                // above.
                sky: reflected.rows(),
                // And the arm, on the background pass's terms below: an
                // atmosphere frame hands the march the sun its LUT was built
                // around, and every other frame — a fixed view's included —
                // the exactly-zero `w` that leaves `ssr.slang` evaluating the
                // gradient it always did.
                atmosphere: match reflected_air {
                    Some(presented) => {
                        let sun = presented.view.sun_direction();
                        [sun[0], sun[1], sun[2], crcbl_shaders::sky::ATMOSPHERE_ON]
                    }
                    None => [0.0, 0.0, 0.0, crcbl_shaders::sky::ATMOSPHERE_OFF],
                },
            },
        )?;
        // The background pass's block: the same two inverses `SsrParams` above
        // carries and the same three gradient rows, so a reflection that missed
        // and the sky behind it cannot be looking at two different skies.
        // Written whether or not this frame adds the pass, on the blocks below's
        // terms — a block written only on the frames that draw one is stale on
        // the frame a caller first calls `set_sky`.
        self.sky_pass.begin_frame(
            device,
            slot,
            inv_projection.to_cols_array(),
            camera.view().inverse().to_cols_array(),
            &gradient,
            sky_view.map(|presented| &presented.view),
        )?;
        Ok(())
    }

    /// Writes the water and grass blocks.
    fn write_content_blocks(
        &self,
        begin: &FrameBegin<'_, '_, '_>,
        lighting: &FrameLighting<'_>,
    ) -> Result<(), HalError> {
        let device = begin.device;
        let camera = begin.camera;
        let frame = begin.frame;
        let slot = begin.slot;
        let extent = begin.extent;
        let view_projection = begin.view_projection;
        let light = lighting.light;
        // The water surface's own block: the sun its scattering is lit by and
        // whether this frame's air is the froxel column's. Written once the
        // passes are built whether or not the frame has water, on the blocks
        // above's terms — and the frame that builds them writes it, because
        // `build_content` ran above. The sun is normalised on `sun_row`'s
        // terms — a caller may hand the renderer any vector, and the shader
        // reads this as a unit direction.
        if let Some(water) = &self.water {
            water.begin_frame(
                device,
                slot,
                crcbl_shaders::water::WaterParams {
                    sun_direction: light.direction.normalize_or_zero().extend(0.0).to_array(),
                    sun_color: light.color.extend(0.0).to_array(),
                    froxels: self.frame_effects.contains(RenderEffects::VOLUMETRIC_FOG),
                },
            )?;
        }
        // The grass field's two blocks: the generation pass's, whose camera is
        // this view's, and the wind's, which the renderer holds for the whole
        // frame. Written on the water block's terms.
        if let Some(grass) = &self.grass {
            grass.begin_frame(
                device,
                slot,
                frame
                    .grass
                    .as_ref()
                    .map_or_else(Default::default, |grass| grass.gen_params(camera.eye)),
                frame.wind,
                crcbl_shaders::grass::Params {
                    limits: [
                        crate::grass::SLOT_CAPACITY,
                        frame
                            .grass
                            .as_ref()
                            .map_or(1, crate::grass::GrassFrame::rows),
                        0,
                        0,
                    ],
                    // **How many pixels a metre spans at one unit of view depth.**
                    // The projection's own `x` scale is `1 / (aspect · tan(fov/2))`
                    // for a perspective camera and `1 / half-width` for an
                    // orthographic one, and half the viewport's width takes a
                    // normalised-device length to pixels — so a card of `w` metres
                    // at a view depth of `d` is `w · this / d` pixels across, which
                    // is exactly what `grassCardLevel` reads. Taken off the very
                    // matrix this frame draws with rather than from the camera's
                    // own fields, so a projection this view resolved differently
                    // cannot disagree with it.
                    screen: [
                        view_projection.x_axis.x * 0.5 * extent.0 as f32,
                        0.0,
                        0.0,
                        0.0,
                    ],
                },
            )?;
        }
        Ok(())
    }

    /// Writes the bloom, resolve-tier and upscale blocks.
    fn write_post_pass_blocks(
        &mut self,
        device: &dyn Device,
        slot: usize,
        extent: (u32, u32),
    ) -> Result<(), HalError> {
        // The bloom chain's blocks, one row per step: each step needs the texel
        // size of the image it reads, and the chain's shape is a function of the
        // extent alone. Written whether or not the chain is in this frame, on
        // the two blocks above's terms — a row nobody reads costs sixteen bytes.
        if let Some(pass) = &self.bloom {
            pass.begin_frame(device, slot, extent)?;
        }
        // The resolve's block: the reciprocal of the extent and three constants.
        // Written on the chain's terms above — a frame that adds no resolve pays
        // for twenty bytes nobody reads, and a block written only on the frames
        // that use it is a block that is stale on the frame a caller switches
        // the effect on.
        if let Some(pass) = &self.fxaa {
            pass.begin_frame(device, slot, extent)?;
        }
        // The higher tier's block: the extent and the two list capacities it
        // implies, written on the resolve's terms above. Sixteen bytes, and a
        // frame that resolves through the other tier pays for them and reads
        // none.
        if let Some(pass) = &mut self.cmaa2 {
            pass.begin_frame(device, slot, extent)?;
        }
        // The upscale's block: the internal extent and its reciprocal. Written
        // on the two above's terms — a frame at full scale adds no upscale pass
        // and pays for sixteen bytes nobody reads, and a block written only on
        // the frames that use it is stale on the frame a caller moves the knob.
        if let Some(pass) = &self.upscale {
            pass.begin_frame(device, slot, extent)?;
        }
        Ok(())
    }

    /// Prepares the occlusion pyramid and begins the frame's cull and
    /// draw-argument pair.
    fn begin_frame_cull(&mut self, begin: &FrameBegin<'_, '_, '_>) -> Result<(), HalError> {
        let device = begin.device;
        let frame = begin.frame;
        let slot = begin.slot;
        let extent = begin.extent;
        let view_projection = begin.view_projection;
        let previous_view_projection = begin.previous_view_projection;
        // The camera and the two selection numbers go to the cull/draw-argument
        // pair as well as into the block above, and they are handed over rather
        // than re-derived: topic 25's uniform cut runs there, the
        // mesh path's per-cluster descent runs off the block, and a frame that
        // selected detail against one camera while drawing with another is a
        // difference nothing in the frame can see.
        //
        // **The eye is the selection's**, which is the camera's unless a caller
        // pinned the primary camera's — `set_frozen_selection_eye`, and the
        // whole of what that feature is. It reaches this parameter block and
        // nothing else: the frustum handed over with it is extracted from this
        // frame's own view-projection, and the frame block written above carries
        // `camera.eye`, so a pinned selection changes which cut is chosen and
        // nothing about what is culled, faced or drawn.
        //
        // **And what the cull does beyond the frustum.** The pyramid is made to
        // match this frame's extent first — a resize replaces it and forgets
        // its history — and a frame with no pyramid to read culls by the
        // frustum alone, which is what a one-texel target gets.
        let history = self.occlusion_pyramid.take_history(extent);
        let cull = match self.draws.occlusion_layout() {
            Some(layout) if frame.occlusion.any() => {
                self.occlusion_pyramid.prepare(device, extent, layout)?;
                if self.occlusion_pyramid.cull_group().is_some() {
                    FrameCull::Occlusion(OcclusionFrame {
                        view_projection,
                        previous_view_projection: previous_view_projection
                            .unwrap_or(view_projection),
                        target: extent,
                        pyramid_levels: self.occlusion_pyramid.levels(),
                        occlusion: frame.occlusion.occlusion,
                        // A first frame has no previous camera, and a chain
                        // just rebuilt holds nothing.
                        history: history && previous_view_projection.is_some(),
                        small_feature_pixels: frame.occlusion.small_feature_pixels,
                    })
                } else {
                    FrameCull::Plain
                }
            }
            _ => FrameCull::Plain,
        };
        self.draws.begin_frame_with(
            device,
            slot,
            &Frustum::from_view_projection(view_projection),
            frame.instance_count,
            crate::draw_gen::Selection {
                camera_position: [
                    frame.selection_eye.x,
                    frame.selection_eye.y,
                    frame.selection_eye.z,
                ],
                lod_params: self.lod_params,
            },
            &cull,
        )?;
        Ok(())
    }
}
