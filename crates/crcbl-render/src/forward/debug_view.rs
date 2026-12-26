//! The debug views the colour frame can draw and the wireframe toggle.

use super::*;

/// Which picture the colour pass draws instead of the shaded one.
///
/// The engine's debug views, as one value rather than as independent booleans,
/// because they are not independent: every one of them rides in a single lane of
/// the frame's uniform block and the shaders test the thresholds outermost
/// first, so a renderer with two of them set draws exactly one.
/// [`ForwardRenderer::debug_view`] is where that order lives, and this is what it
/// answers with — so a menu row, a debug panel and the picture cannot disagree
/// about which view is on.
///
/// **The declaration order is not the precedence** — each view was appended as
/// it arrived, and [`ForwardRenderer::debug_view`] is the one place the order is
/// decided. The sentinels in
/// [`FrameUniforms`](crcbl_shaders::mesh::FrameUniforms) ascend with it, though:
/// see its `HEATMAP_VIEW_ON`, and the shaders test the outermost threshold
/// first.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DebugView {
    /// The lit picture. What every frame draws unless a caller asked otherwise.
    #[default]
    Shaded,
    /// Each cluster shaded by the projected screen-space error the LOD
    /// selection judged it on — [`ForwardRenderer::set_heatmap`].
    Heatmap,
    /// Each cluster tinted by the DAG level it was decimated to —
    /// [`ForwardRenderer::set_lod_view`].
    LodTint,
    /// World-space surface normals — [`ForwardRenderer::set_normals_view`].
    Normals,
    /// The ambient-occlusion channel alone, as grey —
    /// [`ForwardRenderer::set_occlusion_view`].
    AmbientOcclusion,
    /// The motion vector each fragment wrote, stretched and centred on grey —
    /// [`ForwardRenderer::set_motion_view`].
    Motion,
    /// The bent direction the occlusion channel carries beside its scalar, as
    /// `n * 0.5 + 0.5` — [`ForwardRenderer::set_bent_normal_view`]. **Wins over
    /// every other view.**
    BentNormal,
    /// The sun's cascades and the lit tiles beside them — the `D32Float` shadow
    /// atlas itself, letterboxed over the finished frame with a border round
    /// every occupied slot — [`ForwardRenderer::set_atlas_view`].
    ///
    /// **The one view that is a pass rather than a branch in `mesh.slang`**, and
    /// therefore the one whose lane is the off sentinel: the colour pass draws
    /// the shaded picture exactly as it always did and `crate::atlas_view`
    /// replaces it afterwards. That module's header is where the placement is
    /// argued.
    ///
    /// It resolves **below every view above and above [`Self::Cascades`]** — see
    /// [`ForwardRenderer::debug_view`].
    ShadowAtlas,
    /// The shaded picture tinted by the cascade each sun-lit fragment's shadow
    /// was sampled from, with the cross-fade band drawn as the blend of the two
    /// — [`ForwardRenderer::set_cascade_view`].
    ///
    /// **Loses to every other view**, and it is the only one that does. The views
    /// above draw something *instead of* the shaded picture; this one draws the
    /// shaded picture and multiplies it, so there is nothing left for it to
    /// modulate as soon as one of them is on. See
    /// [`ForwardRenderer::debug_view`].
    Cascades,
}

impl DebugView {
    /// What a panel row or a summary line calls it.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Shaded => "shaded",
            Self::Heatmap => "heatmap",
            Self::LodTint => "lod tint",
            Self::Normals => "normals",
            Self::AmbientOcclusion => "ambient occlusion",
            Self::Motion => "motion",
            Self::BentNormal => "bent normal",
            Self::ShadowAtlas => "shadow atlas",
            Self::Cascades => "cascades",
        }
    }
}

impl ForwardRenderer {
    /// Whether `device` can draw the wireframe view at all.
    ///
    /// The question [`set_wireframe`](Self::set_wireframe) answers with an
    /// error, asked **before** anything is switched on — so an application can
    /// tell its user that this device has no wireframe rather than binding a key
    /// that fails, and can say so once at start-up instead of on every press.
    /// WebGPU has no line fill mode at all, so the browser is the case this
    /// exists for and not a hypothetical.
    ///
    /// An associated function rather than a method: it is a fact about the
    /// device, and a caller wants it before it has decided anything.
    #[must_use]
    pub fn supports_wireframe(device: &dyn Device) -> bool {
        device.caps().supports(Features::POLYGON_MODE_LINE)
    }

    /// Draws the scene's triangles as lines, or goes back to filling them.
    ///
    /// **Off by default.** Every sample and every golden image predates the
    /// view, so a renderer nobody has called this on records exactly the frame
    /// it always did.
    ///
    /// # What it is, and what it is not
    ///
    /// The **colour pass** alone changes fill mode. The depth prepass and the
    /// shadow cascades keep drawing filled triangles, because they are what the
    /// occlusion pair and the shadow lookups read and depth drawn as lines is
    /// depth with holes in it. So a wireframe frame is the same geometry, the
    /// same shading and the same lights, rasterised as edges: what was inside a
    /// triangle becomes the clear colour, and what was on its edge stays lit.
    ///
    /// # It is built on the first `true`
    ///
    /// The pipeline is compiled here rather than beside the filled one at
    /// [`with_scene`](Self::with_scene), and that is the trade this
    /// call makes: one pipeline compile on the first press — a hitch, in a view
    /// the user just asked for — against a second compile in the start-up of
    /// every sample, golden run and headless test that never asks for one. Later
    /// calls only flip the switch, and a `false` leaves the pipeline built, for
    /// [`set_ground_grid`](Self::set_ground_grid)'s reason: releasing something
    /// the frames in flight may still be recording against is what
    /// [`destroy`](Self::destroy) — which already requires an idle device — is
    /// for.
    ///
    /// # Errors
    ///
    /// [`HalError::UnsupportedFeatures`] naming
    /// [`Features::POLYGON_MODE_LINE`](crcbl_hal::Features::POLYGON_MODE_LINE)
    /// when `on` is `true` on a device that has not got it — ask
    /// [`supports_wireframe`](Self::supports_wireframe) first. Refused rather
    /// than quietly filled: a caller who asked for a wireframe and got a solid
    /// frame back with no error has no way to tell that from a wireframe of a
    /// solid-looking model.
    ///
    /// [`HalError`] from the pipeline otherwise. **Nothing is left switched on
    /// when either happens**: the view stays as it was.
    pub fn set_wireframe(&mut self, device: &dyn Device, on: bool) -> Result<(), HalError> {
        if !on {
            self.wireframe_on = false;
            return Ok(());
        }
        if self.wireframe_pipeline.is_none() {
            if !Self::supports_wireframe(device) {
                return Err(HalError::UnsupportedFeatures {
                    missing: Features::POLYGON_MODE_LINE,
                });
            }
            let modules = MeshModules::new(device, self.emit, self.culls_clusters)?;
            let line = |cull| {
                modules.color_pipeline(
                    device,
                    self.mesh_pipeline_layout,
                    PolygonMode::Line,
                    cull,
                    "wireframe",
                )
            };
            let [back, none] = MeshModules::SIDES;
            // The twin only where the shaded pass has one — see
            // [`SidedPipelines`] — so a wireframe covers exactly the buckets
            // the shaded frame beside it draws.
            let single = line(back);
            let double = self.mesh_pipeline.double.map(|_| line(none)).transpose();
            modules.destroy(device);
            // **Both or neither.** A caller that got one twin back would draw a
            // frame missing every double-sided surface and nothing would say
            // so; released here rather than kept, because `destroy` is what
            // releases what this field holds and it holds nothing yet.
            let pipelines = match (single, double) {
                (Ok(single), Ok(double)) => SidedPipelines { single, double },
                (Ok(built), Err(error)) | (Err(error), Ok(Some(built))) => {
                    device.destroy_graphics_pipeline(built);
                    return Err(error);
                }
                (Err(error), Ok(None) | Err(_)) => return Err(error),
            };
            self.wireframe_pipeline = Some(pipelines);
        }
        self.wireframe_on = true;
        Ok(())
    }

    /// Whether the colour pass draws lines instead of filled triangles.
    ///
    /// The read-back half of [`set_wireframe`](Self::set_wireframe), and the
    /// observable a test asking "is this frame a wireframe" wants: a renderer
    /// that built the pipeline and then switched it off answers `false`, because
    /// what it draws is what the question is about.
    #[must_use]
    pub const fn wireframe(&self) -> bool {
        self.wireframe_on
    }

    /// Draws each surface's **world-space** normal instead of shading it, so a
    /// modeller can see whether the normals a document carries are sane.
    ///
    /// **Off by default**, on [`set_wireframe`](Self::set_wireframe)'s terms: it
    /// is a tool's view of a document, and every sample and every golden image
    /// predates it. It takes effect on the next
    /// [`begin_frame`](Self::begin_frame), which is what writes the block.
    ///
    /// # What the colours mean
    ///
    /// The conventional encoding, `n * 0.5 + 0.5` into RGB: +X reads red, +Y
    /// green, +Z blue, and a face whose winding was inverted reads the
    /// **complement** of the colour it should have. A missing or degenerate
    /// normal reads as whatever the vertex data actually holds rather than as the
    /// plausible shading a light would have given it, which is the point.
    ///
    /// # World space, not view space
    ///
    /// The two diagnose different things and this one is world space, so a face
    /// keeps its colour while the camera orbits: "is this face inverted" is then
    /// something a modeller *sees*, instead of inferring it from a picture that
    /// re-colours whenever they move. View-space normals answer the other
    /// question — is this normal smooth, is this seam split — by re-colouring on
    /// purpose, and they are not a thing this block could express anyway: it
    /// carries `view_proj` and no separate view matrix, so there is no rotation in
    /// the shader to take a normal into eye space with.
    ///
    /// # It builds nothing and adds no pass
    ///
    /// Unlike the wireframe, which needs a second pipeline and so a device that
    /// can build one: this is one lane of the frame's uniform block — see
    /// [`FrameUniforms::NORMALS_VIEW_ON`] — read by a branch in the fragment
    /// stage every device already runs. There is nothing to refuse and nothing to
    /// release, which is why it cannot fail and there is no `supports_` probe
    /// beside it.
    ///
    /// The tonemap still applies: at
    /// [`DEFAULT_EXPOSURE`](crcbl_shaders::tonemap::DEFAULT_EXPOSURE) its operator
    /// is the identity on `0..=1` and the encoded normal reaches the swapchain
    /// exactly, and at any other exposure the picture is scaled per channel — so
    /// which channel dominates a face never changes, but a caller reading exact
    /// values wants [`set_exposure`](Self::set_exposure) left alone.
    ///
    /// [`FrameUniforms::NORMALS_VIEW_ON`]: crcbl_shaders::mesh::FrameUniforms::NORMALS_VIEW_ON
    pub const fn set_normals_view(&mut self, on: bool) {
        self.normals_view = on;
    }

    /// Draws each cluster tinted by the DAG level it was decimated to, instead
    /// of shading it.
    ///
    /// **The picture cluster LOD's whole claim rests on**: one mesh spanning
    /// several levels across its own surface is a statement a test can assert
    /// and nobody can see, and this is what makes it visible. The mesh path
    /// tints per cluster; the two indirect paths select one level per instance
    /// and have no per-cluster level at all, so they draw one flat grey — which
    /// is the comparison rather than a shortfall.
    ///
    /// Costs what [`set_normals_view`](Self::set_normals_view) costs: one lane
    /// of the frame's uniform block, read by a branch every device already runs.
    /// Nothing to build, nothing to refuse, nothing to release.
    ///
    /// **Wins over the normals view when both are on**, because the two share a
    /// lane and the fragment stage tests this one first.
    pub const fn set_lod_view(&mut self, on: bool) {
        self.lod_view = on;
    }

    /// Whether the colour pass tints clusters by their DAG level.
    ///
    /// **What was asked for, not what is drawn.** The three debug views share
    /// one lane and resolve in one order, so a renderer with this and
    /// [`set_heatmap`](Self::set_heatmap) both on draws the heatmap and still
    /// answers `true` here — the caller's setting is what a caller's toggle has
    /// to read back, and [`debug_view`](Self::debug_view) is what says which one
    /// the frame actually took.
    #[must_use]
    pub const fn lod_view(&self) -> bool {
        self.lod_view
    }

    /// Shades each cluster by the **projected screen-space error** the LOD
    /// selection judged it on, instead of shading it.
    ///
    /// The LOD tint's sibling, and the other half of the LOD pair:
    /// [`set_lod_view`](Self::set_lod_view) answers "which level am I looking
    /// at", and this answers "how close to the budget is this, and where is the
    /// selection about to switch". The number is the one `draw_gen.slang`'s
    /// `group_is_expanded` compared against the budget — a cluster's
    /// *producing* group's error, projected from this frame's eye at this
    /// frame's pixels per unit.
    ///
    /// # What the colours mean
    ///
    /// A ramp that climbs in luminance from a cold floor to white, with a hue
    /// break at each of the two budgets: the hold budget where the hysteresis
    /// band starts, and the expand budget at the top, which is white. So the two
    /// budgets draw themselves as contour lines across the surface, and
    /// "brighter is closer to switching" reads even in a greyscale screenshot.
    /// `mesh_cluster.slang`'s `HEAT_UNDER_LOW` carries the ramp in full, and
    /// `crcbl_shaders`' `the_heatmap_ramp_climbs_in_luminance` is what holds it
    /// to being readable as an ordering.
    ///
    /// A cluster nothing simplified — the original surface, at the bottom of the
    /// DAG — costs exactly zero and takes the ramp's floor.
    ///
    /// # Mesh path only, and that is the capability rather than a shortfall
    ///
    /// A per-cluster error exists only where selection is per cluster.
    /// [`GeometryPath::IndirectCount`] and [`GeometryPath::IndirectPerBatch`]
    /// choose one level per *instance*, so there is no per-cluster number for
    /// them to shade by and `mesh.slang`'s vertex stage writes the same flat grey
    /// the LOD tint gets. Standing the two beside each other is the comparison.
    ///
    /// # It builds nothing and adds no pass
    ///
    /// One lane of the frame's uniform block, on
    /// [`set_normals_view`](Self::set_normals_view)'s terms exactly — plus one
    /// storage-buffer read in the mesh stage, which the mesh path's layout
    /// already carries. Nothing to build, nothing to refuse, nothing to release.
    ///
    /// **Wins over both the LOD tint and the normals view when several are on**;
    /// see [`debug_view`](Self::debug_view), which is that order stated once.
    ///
    /// [`GeometryPath::IndirectCount`]: crcbl_hal::GeometryPath::IndirectCount
    /// [`GeometryPath::IndirectPerBatch`]: crcbl_hal::GeometryPath::IndirectPerBatch
    pub const fn set_heatmap(&mut self, on: bool) {
        self.heatmap = on;
    }

    /// Whether the colour pass shades clusters by their projected error.
    ///
    /// **What was asked for, not what is drawn**, on
    /// [`lod_view`](Self::lod_view)'s terms.
    #[must_use]
    pub const fn heatmap(&self) -> bool {
        self.heatmap
    }

    /// Draws the ambient-occlusion channel alone, as grey, instead of shading.
    ///
    /// One is white and fully occluded is black — the buffer the forward pass
    /// multiplies its ambient term by, shown as itself. **This is how the AO
    /// ladder — GTAO against the eight-tap hemisphere — is compared at all:** a
    /// composited frame shows occlusion times albedo times ambient, and a
    /// difference in the first is not separable from a difference in the other
    /// two by looking at the result.
    ///
    /// # What it draws with occlusion switched off
    ///
    /// White, everywhere. A frame without
    /// [`RenderEffects::AMBIENT_OCCLUSION`] binds a 1×1 white image in place of
    /// a computed channel, and this view shows that image rather than pretending
    /// to a channel nothing computed — no occlusion computed and nothing
    /// occluding here are the same value to the shading, and the view does not
    /// get to disagree with the shading about it.
    ///
    /// # It builds nothing and adds no pass
    ///
    /// One lane of the frame's uniform block, on
    /// [`set_normals_view`](Self::set_normals_view)'s terms exactly. Unlike the
    /// tint and the heatmap it needs nothing from the geometry stage, so it
    /// draws on every [`GeometryPath`] rather than on
    /// the mesh-shader one alone.
    ///
    /// **Wins over every other view when several are on**; see
    /// [`debug_view`](Self::debug_view), which is that order stated once.
    pub const fn set_occlusion_view(&mut self, on: bool) {
        self.occlusion_view = on;
    }

    /// Whether the colour pass draws the occlusion channel instead of shading.
    ///
    /// **What was asked for, not what is drawn**, on
    /// [`lod_view`](Self::lod_view)'s terms.
    #[must_use]
    pub const fn occlusion_view(&self) -> bool {
        self.occlusion_view
    }

    /// Draws each fragment's motion vector instead of shading it.
    ///
    /// The two components are stretched by
    /// [`MOTION_VIEW_SCALE`](crcbl_shaders::mesh::MOTION_VIEW_SCALE) and centred
    /// on grey, into red and green, with blue left at zero. A pixel at rest is
    /// grey in both channels to within one half-float step —
    /// [`MOTION_VIEW_SCALE`](crcbl_shaders::mesh::MOTION_VIEW_SCALE) says why
    /// not exactly — and a surface travelling right and down the screen
    /// brightens both.
    ///
    /// # It is the motion-vector target's only reader today
    ///
    /// The forward pass writes a motion vector into a third colour attachment on
    /// every frame — see [`crate::targets::motion`] — and no pass reads it
    /// yet; TAA (`docs/backlog/rendering-temporal-passes.md`) is the first that
    /// will. This view is therefore what says the subtraction behind it is the
    /// right one, which is why it exists ahead of a consumer.
    ///
    /// # It builds nothing and adds no pass
    ///
    /// One lane of the frame's uniform block, on
    /// [`set_normals_view`](Self::set_normals_view)'s terms exactly, and like
    /// the occlusion view it needs nothing from the geometry stage that a
    /// shaded frame does not already produce — so it draws on every
    /// [`GeometryPath`].
    ///
    /// **Wins over every other view when several are on**; see
    /// [`debug_view`](Self::debug_view), which is that order stated once.
    pub const fn set_motion_view(&mut self, on: bool) {
        self.motion_view = on;
    }

    /// Whether the colour pass draws the motion vector instead of shading.
    ///
    /// **What was asked for, not what is drawn**, on
    /// [`lod_view`](Self::lod_view)'s terms.
    #[must_use]
    pub const fn motion_view(&self) -> bool {
        self.motion_view
    }

    /// Draws the occlusion channel's **bent direction** instead of shading.
    ///
    /// The three channels beside the visibility scalar, passed through as the
    /// colour: the conventional `n * 0.5 + 0.5`, so +X reads red, +Y green and
    /// +Z blue, which is the mapping
    /// [`set_normals_view`](Self::set_normals_view) already uses for a surface
    /// normal. A fragment the occlusion pass had no direction for reads as the
    /// mid grey the zero sentinel encodes to.
    ///
    /// # What it is for
    ///
    /// The bent direction is what the ambient term is sampled *along*, and a
    /// composited frame cannot show it: ambient times albedo times a
    /// direction-dependent irradiance is one colour, and a direction that is
    /// subtly wrong looks like a lighting choice. This draws the direction
    /// alone, which is how a corner that leans the wrong way out of its own
    /// wall is a thing a reviewer sees rather than infers.
    ///
    /// # What it draws with occlusion switched off
    ///
    /// Mid grey, everywhere. A frame without
    /// [`RenderEffects::AMBIENT_OCCLUSION`] binds a 1×1 placeholder holding
    /// [`BENT_NORMAL_NONE`](crcbl_shaders::ssao::BENT_NORMAL_NONE) in those
    /// three channels, and this view shows that image rather than pretending to
    /// a direction nothing computed — which is the same answer the shading
    /// takes, since `mesh.slang` reads that sentinel as "use the shading
    /// normal".
    ///
    /// # It builds nothing and adds no pass
    ///
    /// One lane of the frame's uniform block, on
    /// [`set_normals_view`](Self::set_normals_view)'s terms exactly, and like
    /// the occlusion view it needs nothing from the geometry stage — so it
    /// draws on every [`GeometryPath`].
    ///
    /// **Wins over every other view when several are on**; see
    /// [`debug_view`](Self::debug_view), which is that order stated once.
    pub const fn set_bent_normal_view(&mut self, on: bool) {
        self.bent_normal_view = on;
    }

    /// Whether the colour pass draws the bent direction instead of shading.
    ///
    /// **What was asked for, not what is drawn**, on
    /// [`lod_view`](Self::lod_view)'s terms.
    #[must_use]
    pub const fn bent_normal_view(&self) -> bool {
        self.bent_normal_view
    }

    /// Tints the shaded picture by the **cascade** each sun-lit fragment's
    /// shadow was sampled from.
    ///
    /// The shadows plan's (`docs/rendering.md`) eighth decision made the
    /// cascade switch a band rather than a step, and this is the picture that
    /// band is judged in: each fragment's shading multiplied by
    /// [`CASCADE_TINTS`](crcbl_shaders::mesh::CASCADE_TINTS) of the cascade it
    /// selected, and inside the band by the *blend* of the two — the same weight
    /// the visibility itself was mixed with. So the boundary reads as a
    /// gradient, and a seam where two cascades disagree shows up as a step in
    /// the gradient rather than as a ring somebody has to already suspect.
    ///
    /// # It keeps the shaded picture, which is why it loses to every other view
    ///
    /// Every other view replaces the frame; this one multiplies it, so the geometry
    /// stays readable underneath and the shadow the cascades produced is still
    /// in the picture being coloured. That is also what puts it last in
    /// [`debug_view`](Self::debug_view)'s order: with a replacing view on there
    /// is no shading left for a tint to reach.
    ///
    /// # What it draws where no cascade covers a fragment
    ///
    /// Nothing at all —
    /// [`CASCADE_TINT_NONE`](crcbl_shaders::mesh::CASCADE_TINT_NONE) is white.
    /// A surface facing away from the sun and one past the last cascade's reach
    /// are both that, because neither was sampled through a cascade, and a
    /// frame drawn without [`RenderEffects::SHADOWS`](crate::RenderEffects::SHADOWS) is
    /// white everywhere for the same reason. Colouring those would be inventing
    /// a cascade for a pixel no map covers.
    ///
    /// # It builds nothing and adds no pass
    ///
    /// One lane of the frame's uniform block, on
    /// [`set_normals_view`](Self::set_normals_view)'s terms exactly, and like
    /// the occlusion view it needs nothing from the geometry stage — so it draws
    /// on every [`GeometryPath`].
    pub const fn set_cascade_view(&mut self, on: bool) {
        self.cascade_view = on;
    }

    /// Whether the colour pass tints the picture by the sun's cascades.
    ///
    /// **What was asked for, not what is drawn**, on
    /// [`lod_view`](Self::lod_view)'s terms — and here that gap is the usual
    /// case rather than the corner one: this view loses to every other one, so a
    /// renderer with any of them also on answers `true` here and draws that one.
    #[must_use]
    pub const fn cascade_view(&self) -> bool {
        self.cascade_view
    }

    /// Draws the **shadow atlas itself** over the finished frame: the
    /// `D32Float` image `crate::shadow` budgets, letterboxed at its own aspect,
    /// each texel's stored depth as a grey and a border round every occupied
    /// slot.
    ///
    /// Sundial's atlas viewer, and the answer to a
    /// question no other view can be asked: which slot holds which map, and
    /// which slots hold nothing. A tile that was never rendered into, or
    /// rendered at the wrong viewport, lights a scene *fully* — so the frame it
    /// produces is plausible and every golden blessed from it passes. Here it is
    /// a rectangle that is visibly empty.
    ///
    /// # It is a pass, and it is the only debug view that is
    ///
    /// Every other view rides in one lane of the frame's uniform block and is a
    /// branch in `mesh.slang`, because every other view is a function of the
    /// fragment being shaded. The atlas is not: it is one image the whole frame
    /// shares. So this switch adds `crate::atlas_view`'s full-screen pass to
    /// the frame instead — after the tonemap, in display space, for that
    /// module's reason — and the frame block is byte-identical either way.
    ///
    /// # Where it resolves, and what it costs when it is off
    ///
    /// Below every replacing view and above
    /// [`set_cascade_view`](Self::set_cascade_view)'s tint — see
    /// [`debug_view`](Self::debug_view), which is that order stated once. A
    /// frame that resolved anything else records **no pass**, no pipeline bind
    /// and no block read, which is what makes the off position bit-identical on
    /// `crate::sky_pass`'s terms.
    pub const fn set_atlas_view(&mut self, on: bool) {
        self.atlas_view = on;
    }

    /// Whether the frame draws the shadow atlas over the picture.
    ///
    /// **What was asked for, not what is drawn**, on
    /// [`lod_view`](Self::lod_view)'s terms: a renderer with a replacing view
    /// also on answers `true` here and draws that one.
    #[must_use]
    pub const fn atlas_view(&self) -> bool {
        self.atlas_view
    }

    /// Pins the eye the LOD selection is projected from, so the cut stops
    /// following the camera.
    ///
    /// [`None`] is the default and means "the camera's own eye", which is what
    /// every frame before this existed did. `Some(eye)` selects detail for a
    /// viewer standing at `eye` while the frame is still drawn, culled and lit
    /// from wherever the camera actually is.
    ///
    /// # What it is for
    ///
    /// Per-cluster LOD is only checkable from somewhere other than the point
    /// that chose it. Looked at from the selecting eye, a cut that is far too
    /// coarse and a cut that is exactly right produce the same silhouette —
    /// that is what a screen-space error budget *means* — so the one viewpoint
    /// where a wrong cut cannot be seen is the viewpoint every unfrozen frame is
    /// judged from. Pin the eye and fly away from it, and the boundaries between
    /// levels become geometry a reviewer can walk up to and look at edge-on.
    ///
    /// # Only the selection freezes
    ///
    /// The frame has three places a viewer position is read, and this moves
    /// exactly one of them:
    ///
    /// * **the selection** — `draw_gen.slang`'s `select_level`, which reads
    ///   `DrawGenParams::camera_position` and is the only thing that decides the
    ///   cut. It writes the group hysteresis state that the mesh path's
    ///   amplification stage then descends, so freezing this one field freezes
    ///   the cut on the per-cluster path and the two indirect paths alike. This
    ///   is what moves.
    /// * **the frustum culls** — `cull.slang`'s instance test and
    ///   `mesh_cluster.slang`'s per-cluster one, whose planes are extracted from
    ///   the frame's own view-projection and never read a camera position at
    ///   all. Unaffected, and it has to be: a frame culled against a frustum the
    ///   reviewer has flown out of would draw nothing.
    /// * **the normal cone** — `mesh_cluster.slang`'s `cluster_survives`, which
    ///   reads [`FrameUniforms::camera_position`] and asks which way a cluster
    ///   faces *relative to the viewer*. That question is about the eye the
    ///   picture is drawn from, not the eye it was selected for; frozen, a
    ///   reviewer who flew round to the other side of the face would have every
    ///   cluster now facing them rejected for facing away from a viewpoint
    ///   nobody is standing at. It stays live.
    ///
    /// The split is not new. `DrawGenParams::camera_position` and
    /// [`FrameUniforms::camera_position`] are already separate fields carrying
    /// different values on a shadow cascade — that one holds the sun while this
    /// one stays the camera, because detail is denominated in the camera's
    /// pixels and facing is asked about the light. This freezes the same seam
    /// from the other side, and needs no new binding, no new shader input and no
    /// shader change of any kind.
    ///
    /// # It freezes the cascades' selection too
    ///
    /// [`begin_frame`](Self::begin_frame) hands the same eye to every shadow
    /// cascade's draw generator, because a cascade selects detail for the
    /// *camera* — see [`SHADOW_LOD_BIAS`]. A frozen camera cut over a live
    /// shadow cut would be a shadow silhouette sliding under a fixed one, which
    /// is a difference in the picture that belongs to neither.
    ///
    /// # The heatmap reads the live eye, and says so
    ///
    /// [`set_heatmap`](Self::set_heatmap) shades a cluster by its producing
    /// group's projected error, computed in the mesh stage from
    /// [`FrameUniforms::camera_position`] — the eye that stays live. So under a
    /// frozen selection the two overlays answer different questions: the cut is
    /// the one chosen at the pinned eye, and the heat is what the error would be
    /// if it were chosen from here now. That is readable — flying towards the
    /// face brightens the clusters the frozen cut is not refining, which is the
    /// selection's sensitivity made visible — but it does mean the ramp's
    /// contours stop coinciding with the level boundaries while frozen.
    /// [`set_lod_view`](Self::set_lod_view) is the overlay that composes
    /// unconditionally: a cluster's level is a property of the cut and of
    /// nothing else.
    ///
    /// Carrying the pinned eye into the mesh stage as well would need a second
    /// position in the frame block, which is a new shader input in every backend
    /// for one overlay's benefit, which has not been judged worth it.
    ///
    /// [`FrameUniforms::camera_position`]: crcbl_shaders::mesh::FrameUniforms::camera_position
    pub const fn set_frozen_selection_eye(&mut self, eye: Option<Vec3>) {
        self.frozen_selection_eye = eye;
    }

    /// Where the selection is pinned, or [`None`] while it follows the camera.
    ///
    /// The read-back half of
    /// [`set_frozen_selection_eye`](Self::set_frozen_selection_eye), and what a
    /// debug panel says "frozen at" out of — "frozen" without the position is a
    /// row nobody can act on.
    #[must_use]
    pub const fn frozen_selection_eye(&self) -> Option<Vec3> {
        self.frozen_selection_eye
    }

    /// Which of the debug views the next frame will actually draw.
    ///
    /// **The one place the precedence is decided**, and every other statement of
    /// it in this crate reads it back from here. The switches ride in one float
    /// lane of the frame block — see
    /// [`FrameUniforms::HEATMAP_VIEW_ON`](crcbl_shaders::mesh::FrameUniforms::HEATMAP_VIEW_ON)
    /// — and the shaders test the outermost threshold first, so a sentinel for
    /// an outer view clears every threshold below it. Resolving here rather than
    /// letting each caller guess is what stops "which view is on" being answered
    /// differently by a menu row, a debug panel and the picture.
    #[must_use]
    pub const fn debug_view(&self) -> DebugView {
        if self.bent_normal_view {
            DebugView::BentNormal
        } else if self.motion_view {
            DebugView::Motion
        } else if self.occlusion_view {
            DebugView::AmbientOcclusion
        } else if self.heatmap {
            DebugView::Heatmap
        } else if self.lod_view {
            DebugView::LodTint
        } else if self.normals_view {
            DebugView::Normals
        } else if self.atlas_view {
            // **Below every view above it, and above the tint below.**
            //
            // Below, because every branch before this one is a question about
            // the *picture* — a cluster's error, a surface's normal, the
            // occlusion channel — and this one is not a picture of the scene at
            // all. A caller who left the atlas up and then asked for normals has
            // asked to look at the frame again, and the frame is what the branch
            // above draws; the atlas is one keystroke away and is not lost by
            // being deferred to.
            //
            // Above, because the cascade tint multiplies the shaded picture and
            // this replaces it: a tint on a frame the atlas overwrote would be a
            // tint on the atlas, which is a colour standing for nothing.
            DebugView::ShadowAtlas
        } else if self.cascade_view {
            // **Innermost, and the only view that sits below the others rather
            // than above them.** Every branch before this one draws something
            // *instead of* the shaded picture and returns before the shading; a
            // cascade tint is a multiply on that shading, so there is nothing
            // for it to modulate while one of them is showing and a caller with
            // both on has asked for the picture the outer one draws. The lane
            // says the same thing from the other end — the cascade sentinel is
            // negative, so it clears none of the shaders' thresholds — and
            // `crcbl_shaders`'
            // `the_cascade_view_threshold_lies_below_every_replacing_view` is
            // what holds that half.
            DebugView::Cascades
        } else {
            DebugView::Shaded
        }
    }

    /// [`debug_view`](Self::debug_view) as the value the frame block's lane
    /// carries.
    pub(super) const fn debug_view_lane(&self) -> f32 {
        match self.debug_view() {
            DebugView::BentNormal => mesh::FrameUniforms::BENT_NORMAL_VIEW_ON,
            DebugView::Motion => mesh::FrameUniforms::MOTION_VIEW_ON,
            DebugView::AmbientOcclusion => mesh::FrameUniforms::OCCLUSION_VIEW_ON,
            DebugView::Heatmap => mesh::FrameUniforms::HEATMAP_VIEW_ON,
            DebugView::LodTint => mesh::FrameUniforms::LOD_VIEW_ON,
            DebugView::Normals => mesh::FrameUniforms::NORMALS_VIEW_ON,
            DebugView::Cascades => mesh::FrameUniforms::CASCADE_VIEW_ON,
            // **The off sentinel, and it is not an omission.** This view is a
            // pass rather than a branch in `mesh.slang` — see
            // [`crate::atlas_view`] — so the colour pass draws exactly the
            // shaded picture it always drew and the pass afterwards replaces it.
            // A lane of its own would be a threshold no shader tests.
            DebugView::ShadowAtlas | DebugView::Shaded => mesh::FrameUniforms::NORMALS_VIEW_OFF,
        }
    }

    /// Whether the colour pass draws world-space normals instead of shading.
    ///
    /// The read-back half of [`set_normals_view`](Self::set_normals_view), on
    /// [`wireframe`](Self::wireframe)'s terms: what it draws is what the question
    /// is about.
    #[must_use]
    pub const fn normals_view(&self) -> bool {
        self.normals_view
    }
}
