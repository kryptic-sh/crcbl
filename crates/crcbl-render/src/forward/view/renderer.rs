//! The renderer's management of secondary views: making them, beginning
//! them for a frame and handing their ids back.

use super::*;

/// # Views
///
/// `docs/plan/first-person-rendering.md`'s second camera: a view draws the scene this
/// renderer already holds, through a camera of its own, into a target of its
/// own — and shares every pool, page, probe and shadow map with the primary
/// camera rather than building them again.
impl ForwardRenderer {
    /// Builds a view of this renderer's scene and hands back its id.
    ///
    /// **What a view costs** is one camera's share of the frame and nothing
    /// else: its own cull and draw-argument buffers (sized by the instance
    /// capacity, like the primary camera's), its frame blocks, its light
    /// clustering and the per-frame blocks of every screen-space pass. Geometry,
    /// materials, pages, probes and the shadow atlas are the scene's, and a
    /// view reads them where they already are.
    ///
    /// A view draws nothing until a frame begins it — see
    /// [`begin_view`](Self::begin_view) and
    /// [`add_passes_with_views`](Self::add_passes_with_views).
    ///
    /// # Errors
    ///
    /// [`HalError::InvalidDescriptor`] when [`MAX_VIEWS`] views already exist,
    /// or for a [`ViewBackground::Transparent`] view whose effects name one of
    /// [`ViewBackground::REFUSED_ON_TRANSPARENT`] — a filter that would blend
    /// its coverage edges with the empty background, see that variant — or
    /// for a `queue` that is not the device's graphics queue: the view's
    /// start-up fills are submitted to it and not waited for, on the build's
    /// terms. And whatever the device refuses while building one — in which
    /// case nothing of the view is left behind.
    pub fn create_view(
        &mut self,
        device: &dyn Device,
        queue: QueueHandle,
        desc: &ViewDesc,
    ) -> Result<ViewId, HalError> {
        crcbl_frame::require_frame_queue(device, queue, "a forward renderer's view")?;
        let refused = desc
            .effects
            .intersection(ViewBackground::REFUSED_ON_TRANSPARENT);
        if desc.background.is_transparent() && !refused.is_empty() {
            return Err(HalError::InvalidDescriptor(format!(
                "a transparent view cannot run {refused:?}: an antialiasing filter blends each \
                 edge pixel with the transparent black beside it, which a straight-alpha consumer \
                 draws as a dark fringe. Take them out of `ViewDesc::effects`, as \
                 `ViewDesc::transparent()` does"
            )));
        }
        let free = (0..MAX_VIEWS - 1)
            .find(|index| self.views.get(*index).is_none_or(Option::is_none))
            .ok_or_else(|| {
                HalError::InvalidDescriptor(format!(
                    "a forward renderer draws at most {MAX_VIEWS} views, the primary camera \
                     included, and every one is in use"
                ))
            })?;
        let id = ViewId(u8::try_from(free + 1).unwrap_or_else(|_| unreachable!("below MAX_VIEWS")));
        let probes: Vec<BufferHandle> = (0..FRAMES_IN_FLIGHT)
            .map(|frame| self.probes.buffer(frame))
            .collect();
        let probe_visibility = self.probe_visibility_placeholder.view;
        // Its own batch, submitted before this returns: a view created after
        // the build has no build's batch to join, and the caller may draw it
        // on the next frame. Not waited for, on the build's batch's terms —
        // the next frame is on the same queue, after it — so a view made
        // between frames no longer drains the device.
        let mut uploads = UploadBatch::new(device, queue, "view");
        // `create_view` takes no service, so its batch runs none.
        let pipelines = ViewPipelines::new(device, &mut || {})?;
        let view = View::build(
            device,
            &mut uploads,
            &ViewInputs {
                id,
                effects: desc.effects,
                // What the last frame drew, through this view's own mask: the
                // best guess at what its first frame will.
                expected: View::drawn_effects(self.frame_effects, desc.effects, desc.lighting),
                // Below full scale a view that is not transparent is drawn
                // below its target, whatever extent that target turns out to
                // be — see `view_extent`.
                expected_upscale: self.render_scale < 1.0 && !desc.background.is_transparent(),
                background: desc.background,
                lighting: desc.lighting,
                target_format: self.target_format,
                emit: self.emit,
                instances: self.instances.buffers(),
                mesh_table: self.pool.table_buffer(),
                // The renderer's set, not a new one: a view builds buffers and
                // groups for its cull and compiles nothing for it.
                draw_pipelines: &self.draw_pipelines,
                bucket_meshes: &self.draw_tables.bucket_meshes,
                bucket_modes: &self.bucket_modes,
                bucket_clusters: &self.draw_tables.bucket_clusters,
                bucket_cluster_bases: &self.draw_tables.bucket_cluster_bases,
                mesh_levels: &self.draw_tables.mesh_levels,
                level_groups: &self.draw_tables.level_groups,
                level_meshes: &self.draw_tables.level_meshes,
                instance_capacity: self.draw_tables.instance_capacity,
                light_capacity: self.draw_tables.light_capacity,
                clusters: self.clusters.as_ref(),
                task_lanes: task_lanes(self.culls_clusters),
                mesh_layout: self.mesh_layout,
                vertices: self.pool.vertex_buffer(),
                draw_constants: self.draw_constants,
                materials: self.materials.buffer(),
                // What each slot's groups name today, so a view built while a
                // new anisotropy or a replaced page is still moving through the
                // ring is adopted on the same frames the primary camera's
                // groups are.
                pages: &self.slot_pages,
                probes: &probes,
                specular_dfg: self.specular_dfg.view,
                ltc_table: self.ltc_table.view,
                sky_prefilter: self.sky_prefilter.view,
                shadow_map: self.shadow.shadow_atlas_view,
                shadow_sampler: self.shadow.shadow_sampler,
                ambient_occlusion: self.ambient_occlusion_placeholder.view,
                contact_shadow: self.contact_shadow_placeholder.view,
                probe_visibility,
            },
            pipelines,
            &mut || {},
        )?;
        // The last fallible step: a failed submit leaves nothing pending.
        match uploads.submit_deferred() {
            Ok(pending) => self.uploads_in_flight.push(pending),
            Err(error) => {
                view.destroy(device);
                return Err(error);
            }
        }
        if self.views.len() <= free {
            self.views.resize_with(free + 1, || None);
        }
        self.views[free] = Some(view);
        Ok(id)
    }

    /// Releases `view` and hands its id back.
    ///
    /// **Every instance is drawn in the view the id names next**: the bit this
    /// view hid instances with is cleared from every record, so a view created
    /// later under the same id starts from [`ViewMask::ALL`] rather than from
    /// what a view it never was had hidden.
    ///
    /// Like [`destroy`](Self::destroy), the caller's to call once no frame in
    /// flight still names the view's buffers and groups. Any start-up upload
    /// not yet retired is waited for first — a view destroyed before a frame
    /// has run past its own fills would otherwise release what they write.
    ///
    /// # Panics
    ///
    /// If `view` is [`ViewId::PRIMARY`], which lives as long as the renderer,
    /// or names no view this renderer built.
    pub fn destroy_view(&mut self, device: &dyn Device, view: ViewId) {
        assert!(
            view != ViewId::PRIMARY,
            "the primary camera is released with the renderer, not on its own"
        );
        let built = self
            .views
            .get_mut(view.index() - 1)
            .and_then(Option::take)
            .unwrap_or_else(|| panic!("{view:?} is not a view this renderer built"));
        // Every pending upload rather than this view's alone: the list does
        // not say whose each is, and once frames have run past them it is
        // usually empty.
        self.wait_for_uploads(device, "destroy_view");
        built.destroy(device);
        self.instances.clear_flags(view.hidden_bit());
    }

    /// Writes `view`'s blocks for this frame, drawn through `camera` into a
    /// target of `extent`.
    ///
    /// **After [`begin_frame`](Self::begin_frame), in the same frame**, which is
    /// what rotated the instance ring, skinned what moves and fitted the shadow
    /// maps: a view writes into the slot that call chose, lit by the sun it was
    /// handed and shadowed through the maps the primary camera's frame draws —
    /// unless its [`ViewDesc::lighting`] fixes a light of its own. A view begun and then not named in
    /// [`add_passes_with_views`](Self::add_passes_with_views) records nothing.
    ///
    /// # Errors
    ///
    /// [`HalError`] if one of the view's blocks could not be written.
    ///
    /// # Panics
    ///
    /// If `view` is [`ViewId::PRIMARY`] — its blocks are `begin_frame`'s — or
    /// names no view this renderer built, or if no frame has begun.
    pub fn begin_view(
        &mut self,
        device: &dyn Device,
        view: ViewId,
        camera: &Camera,
        extent: (u32, u32),
    ) -> Result<(), HalError> {
        assert!(
            view != ViewId::PRIMARY,
            "the primary camera's blocks are written by `begin_frame`"
        );
        let background = self
            .views
            .get(view.index() - 1)
            .and_then(Option::as_ref)
            .unwrap_or_else(|| panic!("{view:?} is not a view this renderer built"))
            .background;
        let scene = self
            .frame_scene
            .take()
            .expect("`begin_view` follows the `begin_frame` that opened the frame");
        let mut frame = self.view_frame(&scene, extent, self.instances.slot_count(), camera.eye);
        frame.extent = self.view_extent(background, extent);
        let written = self
            .views
            .get_mut(view.index() - 1)
            .and_then(Option::as_mut)
            .unwrap_or_else(|| panic!("{view:?} is not a view this renderer built"))
            .begin_frame(device, camera, &frame, self.sky_view.as_ref());
        self.frame_scene = Some(scene);
        written.map(|_| ())
    }

    /// Sets the views `handle` is drawn in. Every instance starts in
    /// [`ViewMask::ALL`].
    ///
    /// **A camera's cull and nothing else**: a view the instance is hidden from
    /// rejects it before testing a bound, and every shadow map still draws it —
    /// so a weapon hidden from a scope's view goes on casting the shadow the
    /// primary camera sees.
    ///
    /// Not a move: the record's transform history is left as it is, so a
    /// visibility change does not report motion. A stale handle is ignored, on
    /// [`set_instance`](Self::set_instance)'s terms.
    pub fn set_instance_views(&mut self, handle: InstanceHandle, views: ViewMask) {
        if let Some(record) = self.instances.get(handle) {
            let flags =
                (record.flags & !mesh::GpuInstance::HIDDEN_VIEWS_MASK) | views.hidden_bits();
            self.instances.set_flags(handle, flags);
        }
    }

    /// The views `handle` is drawn in, or `None` for a stale handle.
    #[must_use]
    pub fn instance_views(&self, handle: InstanceHandle) -> Option<ViewMask> {
        self.instances
            .get(handle)
            .map(|record| ViewMask::from_flags(record.flags))
    }

    /// `view`'s draw generator — [`draws`](Self::draws) for a view other than
    /// the primary camera.
    ///
    /// # Panics
    ///
    /// If `view` names no view this renderer built.
    #[must_use]
    pub fn view_draws(&self, view: ViewId) -> &DrawGen {
        if view == ViewId::PRIMARY {
            return &self.primary.draws;
        }
        &self
            .views
            .get(view.index() - 1)
            .and_then(Option::as_ref)
            .unwrap_or_else(|| panic!("{view:?} is not a view this renderer built"))
            .draws
    }

    /// The target's aspect and the internal extent a frame into `target` is
    /// drawn at.
    ///
    /// **The aspect is the target's and the extent is the internal render
    /// extent's.** What a viewer sees is the target: the upscale maps the whole
    /// internal image onto the whole of it, so a frame composed for the internal
    /// extent's own aspect would be composed for a rectangle nobody looks at.
    /// What the rounding of the two extents leaves is a sub-pixel
    /// non-squareness in the internal target, which the upscale undoes on the
    /// way out.
    ///
    /// A minimised window reports a zero extent in *either* dimension, and
    /// `Projection::matrix` asserts a finite positive aspect. Guarding only the
    /// height left `extent.0 == 0` producing `0.0`, which trips that assert and
    /// takes the frame loop down with it.
    ///
    /// The extent is the one a frame is *drawn* at, which is the caller's at a
    /// render scale of `1.0` and smaller below it. Every use of it sizes
    /// something — the cluster grid, the LOD metric's pixel budget, the Hi-Z
    /// pyramid's height, the bloom chain, the resolve's texel size — and every
    /// one of those wants the extent the pixels are actually at. See
    /// [`Self::set_render_scale`] — and taken at the scale the frame's
    /// `begin_frame` froze, [`Self::frame_render_scale`], so a view begun after
    /// a scale moved is drawn at the frame's scale and not the next one's.
    pub(in crate::forward) fn frame_extents(&self, target: (u32, u32)) -> (f32, (u32, u32)) {
        let aspect = if target.0 == 0 || target.1 == 0 {
            1.0
        } else {
            target.0 as f32 / target.1 as f32
        };
        (aspect, Self::scaled_extent(self.frame_render_scale, target))
    }

    /// The internal extent a secondary view with `background` is drawn at, for
    /// a target of `target`: [`frame_extents`](Self::frame_extents)' answer,
    /// except that a [`ViewBackground::Transparent`] view is always drawn at
    /// its target's own extent — the upscale would filter its coverage edges,
    /// see that variant.
    pub(in crate::forward) fn view_extent(
        &self,
        background: ViewBackground,
        target: (u32, u32),
    ) -> (u32, u32) {
        if background.is_transparent() {
            target
        } else {
            self.frame_extents(target).1
        }
    }

    /// What every view's [`View::begin_frame`] reads of this frame, for a view
    /// drawn into a target of `target_extent`.
    pub(in crate::forward) fn view_frame<'s>(
        &self,
        scene: &'s FrameScene,
        target_extent: (u32, u32),
        instance_count: u32,
        selection_eye: Vec3,
    ) -> ViewFrame<'s> {
        let (aspect, extent) = self.frame_extents(target_extent);
        // The frame's gradient, resolved once and handed to all three of the
        // things that want a sky: the L1 projection below for the ambient term,
        // the march's block for a reflection that hit nothing, and the pass that
        // draws the background. One `SkyGradient` rather than three readings of
        // the field, so the sky a surface is lit by cannot differ from the one
        // behind it.
        //
        // An atmosphere replaces the gradient outright — see `set_atmosphere`.
        // `gradient_fit` is what the reflection pass and the background's own
        // gradient rows take, `irradiance` is the ambient term, and the LUT
        // itself is what the background samples. The first two are taken when
        // a march finishes rather than here — see `PresentedSky` — so a frame
        // whose sun has not moved reads them.
        let sky_view = self.sky_view.as_ref();
        let gradient = match sky_view {
            Some(presented) => presented.gradient,
            None => self.sky.gradient(),
        };
        // Projected on the host — once per gradient, and for an atmosphere once
        // per completed march rather than once per frame — which is also why
        // the shading rule that governs `mesh.slang` has nothing to say about
        // it: these coefficients reach every backend as uploaded numbers.
        let sky_irradiance = match sky_view {
            Some(presented) => presented.irradiance,
            None => gradient.irradiance(),
        };
        ViewFrame {
            slot: self.frame,
            serial: self.frame_serial,
            aspect,
            extent,
            target_extent,
            effects: self.frame_effects,
            instance_count,
            selection_eye,
            lod_error_budget: self.lod_error_budget,
            lod_hold_ratio: self.lod_hold_ratio,
            scene,
            // Whether this frame's slot has water, as `begin_frame` uploaded it
            // before any view began — the value `add_passes` records from.
            water: self.water.has_water(self.frame),
            // The field as `begin_frame` froze it, and the weather over it.
            // Read here rather than in `View::begin_frame` because that method
            // takes `&mut self` on the view and the field is the *renderer's*.
            grass: self.frame_grass,
            wind: self.wind,
            fog: self.fog,
            probe_volume: self.probe_volume,
            attribute_base: self.pool.attribute_base(),
            gradient,
            sky_irradiance,
            debug_view_lane: self.debug_view_lane(),
            exposure: self.exposure,
            exposure_adaptation: self.exposure_adaptation,
            tonemap_curve: self.resolved_tonemap_curve(),
            occlusion: self.resolved_occlusion_culling(),
        }
    }
}
