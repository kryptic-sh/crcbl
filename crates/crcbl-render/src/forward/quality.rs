//! Exposure, tonemap curve, render scale, anisotropy, LOD budgets and effect requests.

use super::*;

impl ForwardRenderer {
    /// The pixel budget the descent compares a group's projected error against.
    ///
    /// One pixel until this is called — see the constant this crate keeps it
    /// in. Larger is coarser: a group
    /// projecting *over* the budget is expanded and its children are drawn, so
    /// raising it stops the descent higher up the DAG.
    ///
    /// Takes effect at the next [`begin_frame`](Self::begin_frame), which is
    /// what writes it into the frame block.
    pub const fn set_lod_error_budget(&mut self, budget: f32) {
        self.lod_error_budget = budget;
    }

    /// The budget this renderer selects under unless
    /// [`set_lod_error_budget`](Self::set_lod_error_budget) says otherwise, and
    /// the ratio the hold budget sits at below whichever one is in force.
    ///
    /// Public because a test that drives a camera across a level boundary has to
    /// know where the boundary is, and where it is depends on both numbers —
    /// re-deriving either in the test would be a second copy to drift.
    pub const LOD_ERROR_BUDGET: f32 = LOD_ERROR_BUDGET;

    /// See [`LOD_ERROR_BUDGET`](Self::LOD_ERROR_BUDGET).
    pub const LOD_HOLD_RATIO: f32 = LOD_HOLD_RATIO;

    /// How far below the budget an already-expanded group is held before it
    /// collapses again — topic 25's hysteresis, as a fraction of
    /// the budget.
    ///
    /// [`LOD_HOLD_RATIO`](Self::LOD_HOLD_RATIO) until this is called. **A ratio
    /// of one removes the band**, which makes the two budgets equal and the
    /// previous frame's answer stop mattering — the setting a test uses to show
    /// that the band is what stops a drifting camera flickering, on the same
    /// code path and one number apart.
    ///
    /// Takes effect at the next [`begin_frame`](Self::begin_frame), which is
    /// what writes it into the two params blocks.
    pub const fn set_lod_hold_ratio(&mut self, ratio: f32) {
        self.lod_hold_ratio = ratio;
    }

    /// What the last [`begin_frame`](Self::begin_frame) handed the descent:
    /// pixels per unit at one unit from the eye, and the pixel budget.
    ///
    /// Pixels per unit at one unit from the eye, the budget an unexpanded group
    /// starts expanding over, and the budget an expanded one is held down to.
    ///
    /// What `ClusterDag::expand` takes, so a caller reading
    /// [`cluster_selection`](Self::cluster_selection) back can run the same
    /// frames host-side rather than re-deriving the numbers from the camera and
    /// hoping they agree. `[0.0, 0.0, 0.0]` before the first frame.
    #[must_use]
    pub const fn lod_params(&self) -> [f32; 3] {
        self.primary.lod_params
    }

    /// The same three numbers the **shadow cascades** selected under, which is
    /// [`lod_params`](Self::lod_params) with both budgets multiplied by
    /// [`SHADOW_LOD_BIAS`] — topic 25's shadow LOD bias, as the
    /// parameters it actually reaches the GPU as.
    ///
    /// The pixels-per-unit is the camera's, unchanged, because the cascades
    /// select from the camera's eye at the camera's scale; see
    /// [`begin_frame`](Self::begin_frame). `[0.0, 0.0, 0.0]` before the first
    /// frame.
    #[must_use]
    pub const fn shadow_lod_params(&self) -> [f32; 3] {
        self.shadow.shadow_lod_params
    }

    /// Sets the multiplier the tonemap pass applies before its clamp, clamped
    /// into [`EXPOSURE_MIN`]`..=`[`EXPOSURE_MAX`].
    ///
    /// **The default is [`crcbl_shaders::tonemap::DEFAULT_EXPOSURE`]**, which is
    /// the value `tonemap.slang` held as a compile-time constant until this
    /// became a runtime one — so a renderer nobody calls this on draws the frame
    /// it always drew, and every golden image is untouched.
    ///
    /// It takes effect on the next
    /// [`begin_frame`](Self::begin_frame), which is what writes the block: a
    /// frame already recorded reads the value it was recorded with.
    ///
    /// **The clamp is here rather than at the call site** so that no caller can
    /// reach a picture it cannot get back from, and so that a control which
    /// steps by reading this back and setting a multiple of it — which is what
    /// [`exposure`](Self::exposure) is for — cannot wind up past the end and
    /// then need as many presses to come back.
    pub const fn set_exposure(&mut self, exposure: f32) {
        // `max` then `min` rather than `f32::clamp`: `clamp` propagates a NaN,
        // and a NaN reaching the block is a frame of NaN pixels with no key to
        // press to get out of it. `f32::max` returns the bound instead, so a NaN
        // lands on `EXPOSURE_MIN` — dark, and one press from being bright again.
        self.exposure = exposure.max(EXPOSURE_MIN).min(EXPOSURE_MAX);
    }

    /// How far auto-exposure may travel toward its measurement in one frame.
    ///
    /// **[`None`] is the whole distance**, which is what a renderer nobody
    /// calls this on does and what the pass did before adaptation existed — so
    /// no golden moved when this arrived. A view that wants the roll asks, and
    /// asks *every frame*, because [`ExposureAdaptation`] carries that frame's
    /// own delta: this crate has no clock, and the frame time lives where the
    /// frame loop is.
    ///
    /// It takes effect on the next [`begin_frame`](Self::begin_frame), which is
    /// what writes the block, and it does nothing at all on a frame that did not
    /// ask for [`RenderEffects::AUTO_EXPOSURE`] — the passes that read it are
    /// the ones that bit adds.
    pub const fn set_exposure_adaptation(&mut self, adaptation: Option<ExposureAdaptation>) {
        self.exposure_adaptation = adaptation;
    }

    /// What [`set_exposure_adaptation`](Self::set_exposure_adaptation) was last
    /// handed.
    #[must_use]
    pub const fn exposure_adaptation(&self) -> Option<ExposureAdaptation> {
        self.exposure_adaptation
    }

    /// Which operator the tonemap pass runs on the exposed scene colour.
    ///
    /// **The ACES fit by default**, because this renderer shades in linear HDR
    /// and the roll-off is what that range is for. What a caller asks *for* here
    /// is therefore usually the other one: `tonemap.slang`'s clamp is the
    /// identity on `0..=1`, so display-referred content reaches the swapchain
    /// exactly, and a fixture that predicts a code value from a host model of
    /// the shading needs the frame to stay scene-referred. Every 2D sample in
    /// this tree draws through `crate::sprite_pass` and `crate::ui_pass`
    /// instead, so none of them reaches this pass at all.
    ///
    /// It takes effect on the next [`begin_frame`](Self::begin_frame), for
    /// [`set_exposure`](Self::set_exposure)'s reason: the block is written
    /// there, and a frame already recorded reads the value it was recorded
    /// with.
    ///
    /// **There is nothing to refuse and no `supports_` probe beside it.** The
    /// selector is a lane of a uniform block read by a branch every device
    /// already runs, so unlike the wireframe there is no second pipeline for a
    /// device to decline to build.
    pub const fn set_tonemap_curve(&mut self, curve: tonemap::TonemapCurve) {
        self.tonemap_curve = curve;
    }

    /// The operator in force, on [`exposure`](Self::exposure)'s terms: the
    /// value the next frame will be drawn with.
    #[must_use]
    pub const fn tonemap_curve(&self) -> tonemap::TonemapCurve {
        self.tonemap_curve
    }

    /// How large the internal render target is as a fraction of the extent
    /// [`begin_frame`](Self::begin_frame) is handed, clamped to
    /// `MIN_RENDER_SCALE..=1.0`.
    ///
    /// **This is the largest performance knob this renderer has.** Every pass
    /// before the upscale costs what its extent costs, so a scale of `0.7` is
    /// roughly half the shading work of `1.0`; the UI is composited onto the
    /// target afterwards at native resolution, so text stays sharp while the 3D
    /// frame gets cheap. `docs/rendering.md` (_What the deleted
    /// 48-post-processing plan left behind_) is where that trade is written down.
    ///
    /// **`1.0` is not a special case with a fast path, it is the absence of the
    /// feature.** At full scale the internal extent *is* the caller's, the post
    /// chain writes the target directly, and no upscale pass is recorded — which
    /// is what makes a renderer nobody has called this on draw the frame it drew
    /// before the knob existed, bit for bit.
    ///
    /// **Above `1.0` is clamped away rather than supported.** Supersampling
    /// wants a box or Lanczos reduction and `upscale.slang` is a Catmull-Rom
    /// *reconstruction*; running it as a minification filter would alias, which
    /// is the opposite of what a caller asking for it wants. A non-finite scale
    /// is clamped to `1.0` for the same reason a `NaN` extent would be refused:
    /// the failure it produces is a zero-sized target somewhere downstream.
    ///
    /// Takes effect on the next [`begin_frame`](Self::begin_frame), on
    /// [`set_exposure`](Self::set_exposure)'s terms exactly — a frame already
    /// recorded is drawn at the scale it was recorded with.
    pub fn set_render_scale(&mut self, scale: f32) {
        self.render_scale = if scale.is_finite() {
            scale.clamp(MIN_RENDER_SCALE, 1.0)
        } else {
            1.0
        };
    }

    /// The render scale in force, after the clamp
    /// [`set_render_scale`](Self::set_render_scale) applied.
    ///
    /// The read-back half, on [`exposure`](Self::exposure)'s terms.
    #[must_use]
    pub const fn render_scale(&self) -> f32 {
        self.render_scale
    }

    /// The anisotropy the base-colour page is sampled with, in force from the
    /// next [`begin_frame`](Self::begin_frame).
    ///
    /// Topic 43's filtering rung, the player's half:
    /// [`anisotropy_for`](Self::anisotropy_for) is what a renderer nobody has
    /// called this on samples with, and this is what a settings row moves it
    /// to. Clamped to `1.0..=max_sampler_anisotropy` where the device was
    /// granted [`Features::SAMPLER_ANISOTROPY`] and to exactly `1.0` where it
    /// was not — the row can turn the filter off or push it to the device's
    /// ceiling, and nothing it asks reaches a `create_sampler` that would
    /// refuse it. A value that is not a number is the default, on
    /// [`set_render_scale`](Self::set_render_scale)'s terms.
    ///
    /// **A sampler is a resource a bind group holds by handle**, so a new
    /// anisotropy is a new sampler, and every group of the mesh layout has to
    /// be rebuilt to name it. That happens per frame slot, at the slot's own
    /// `begin_frame`, which is the moment the ring guarantees the slot's
    /// previous submission has retired — the guarantee every host write in
    /// that call already leans on — so a frame in flight goes on naming the
    /// sampler it was recorded with, and the replaced sampler is destroyed once
    /// no slot names it. This call creates the sampler and nothing else, and
    /// asking for the anisotropy already in force creates nothing.
    ///
    /// # Errors
    ///
    /// `create_sampler`'s, and the renderer is unchanged — the sampler in force
    /// stays in force.
    pub fn set_anisotropy(&mut self, device: &dyn Device, anisotropy: f32) -> Result<(), HalError> {
        let caps = device.caps();
        let ceiling = if caps.features.contains(Features::SAMPLER_ANISOTROPY) {
            caps.limits.max_sampler_anisotropy
        } else {
            1.0
        };
        let wanted = if anisotropy.is_finite() {
            anisotropy.clamp(1.0, ceiling)
        } else {
            Self::anisotropy_for(&caps)
        };
        // Bit-equal rather than within an epsilon: both sides came out of the
        // same clamp, and a row that lands on the value in force must not
        // rebuild every group for it.
        if wanted.to_bits() == self.anisotropy.to_bits() {
            return Ok(());
        }
        let sampler = Self::create_page_sampler(device, wanted)?;
        self.retired_pages
            .push(RetiredPage::Sampler(std::mem::replace(
                &mut self.base_color_sampler,
                sampler,
            )));
        self.anisotropy = wanted;
        Ok(())
    }

    /// The anisotropy in force, after the clamp
    /// [`set_anisotropy`](Self::set_anisotropy) applied.
    ///
    /// The read-back half, on [`render_scale`](Self::render_scale)'s terms.
    #[must_use]
    pub const fn anisotropy(&self) -> f32 {
        self.anisotropy
    }

    /// The anisotropy the base-colour page's sampler is created with on a
    /// device of `caps`: [`DEFAULT_ANISOTROPY`] clamped to
    /// [`Limits::max_sampler_anisotropy`](crcbl_hal::Limits) where
    /// [`Features::SAMPLER_ANISOTROPY`] was granted, and `1.0` where it was
    /// not.
    ///
    /// **Granted, not supported.** The feature is optional at every open site —
    /// [`Features::GPU_DRIVEN`] does not carry it — and a device opened without
    /// asking refuses a sampler above one even on hardware that has it, which
    /// is the shape every backend's `create_sampler` documents. So the question
    /// is what this device was opened *with*, and a caller that wants the
    /// default anisotropy has to name the feature beside the others it asks
    /// for. `crcbl-webgpu` withholds the feature and reports a ceiling of one,
    /// so through this function a browser samples isotropically
    /// (`docs/browser.md`, _Anisotropy: the limit says one, the replayer
    /// passes more through_).
    #[must_use]
    pub fn anisotropy_for(caps: &DeviceCaps) -> f32 {
        if caps.features.contains(Features::SAMPLER_ANISOTROPY) {
            DEFAULT_ANISOTROPY.min(caps.limits.max_sampler_anisotropy)
        } else {
            1.0
        }
    }

    /// The base-colour page's sampler at `anisotropy`, which the caller has
    /// already held to the device — [`anisotropy_for`](Self::anisotropy_for)
    /// at build, [`set_anisotropy`](Self::set_anisotropy)'s clamp after.
    ///
    /// **Trilinear over the whole chain, anisotropic where the device is** —
    /// topic 43's filtering rung: a minified surface
    /// reads the level its footprint matches instead of shimmering through
    /// level 0, a magnified one blends four texels instead of stepping between
    /// them, and a surface at a grazing angle keeps its detail along the long
    /// axis of its footprint rather than blurring to the short one. A second
    /// sampler object rather than sharing the tonemap's, so a capture names
    /// each for what it filters.
    ///
    /// **`Repeat`, not `ClampToEdge`**, and that is what `mesh.slang`'s
    /// `TILING_PHYSICAL` needs: a physical UV runs to `world_extent /
    /// tile_metres`, past `0..1` on any face wider than one tile, and only a
    /// wrapping address mode makes the page tile across it rather than
    /// smearing its edge row. `TILING_AUTHORED` is unaffected — its UV is the
    /// vertex's, which the meshes author inside `0..1`, so a wrapped and a
    /// clamped read return the same nearest texel for it.
    pub(super) fn create_page_sampler(
        device: &dyn Device,
        anisotropy: f32,
    ) -> Result<SamplerHandle, HalError> {
        device.create_sampler(&SamplerDesc {
            label: Some("material base colour"),
            mag_filter: FilterMode::Linear,
            min_filter: FilterMode::Linear,
            mip_filter: FilterMode::Linear,
            address_mode: [SamplerAddressMode::Repeat; 3],
            anisotropy,
            ..SamplerDesc::default()
        })
    }

    /// The extent the next frame handed `target` is actually drawn at, at the
    /// render scale in force.
    ///
    /// Test-only: a frame takes its extents at the scale its `begin_frame`
    /// froze, through [`scaled_extent`](Self::scaled_extent), and this is the
    /// prediction a test checks that against.
    #[cfg(all(test, not(target_arch = "wasm32")))]
    pub(super) fn internal_extent(&self, target: (u32, u32)) -> (u32, u32) {
        Self::scaled_extent(self.render_scale, target)
    }

    /// The extent a frame handed `target` is drawn at under `scale` — what a
    /// frame's own extents are taken at, with
    /// [`frame_render_scale`](Self::frame_render_scale).
    ///
    /// Rounds rather than truncates, and floors at one texel in each dimension:
    /// a zero here would reach a transient image description, and an image of
    /// zero extent is a device error rather than a small frame. A caller who
    /// minimised the window already hands a zero extent through, and that path
    /// is unchanged — `max(1)` on a zero is one either way.
    pub(super) fn scaled_extent(scale: f32, target: (u32, u32)) -> (u32, u32) {
        if scale >= 1.0 {
            return target;
        }
        let scale = f64::from(scale);
        (
            ((f64::from(target.0) * scale).round() as u32).max(1),
            ((f64::from(target.1) * scale).round() as u32).max(1),
        )
    }

    /// The exposure in force, after the clamp
    /// [`set_exposure`](Self::set_exposure) applied.
    ///
    /// The read-back half, on [`ground_grid`](Self::ground_grid)'s terms: what a
    /// caller wants is the number the frame is drawn with, not the one it asked
    /// for — which is also what makes a multiplicative step land on the end of
    /// the range rather than run past it.
    #[must_use]
    pub const fn exposure(&self) -> f32 {
        self.exposure
    }

    /// The three layers a caller supplies to the toggle resolution order — see
    /// [`crate::effects`].
    ///
    /// Read back rather than only written, so a caller changing one layer does
    /// not have to remember the other two: take this, edit the field it owns,
    /// hand it back to [`set_effect_request`](Self::set_effect_request).
    #[must_use]
    pub const fn effect_request(&self) -> EffectRequest {
        self.effect_request
    }

    /// Replaces all three requested layers, and resolves them at the next
    /// [`begin_frame`](Self::begin_frame).
    ///
    /// **The frame in flight does not move.** `begin_frame` freezes what it
    /// resolved and [`add_passes`](Self::add_passes) records that, because the
    /// two halves of a frame have to agree about which culls were parametrised:
    /// `begin_frame` skips a shadow cull's parameter write when shadows are off
    /// and `add_passes` skips its dispatch, and a request landing between the two
    /// would dispatch a cull against numbers nothing zeroed.
    pub const fn set_effect_request(&mut self, request: EffectRequest) {
        self.effect_request = request;
    }

    /// Replaces the **camera** layer with what `stack` asks for, and leaves the
    /// other three where they are.
    ///
    /// The file half of [`crate::stack`] reaching the renderer: a view that has
    /// a render stack writes it here, and the player's `[engine.video]` clamp,
    /// the antialiasing rung they picked and any programmatic override are
    /// untouched — which is the property that makes the four layers four rather
    /// than one. A caller that wants to move more than this layer builds an
    /// [`EffectRequest`] and uses
    /// [`set_effect_request`](Self::set_effect_request).
    ///
    /// **The frame in flight does not move**, on `set_effect_request`'s terms
    /// and for its reason: this writes the request and
    /// [`begin_frame`](Self::begin_frame) is what resolves it.
    pub const fn set_camera_stack(&mut self, stack: &CameraStack) {
        self.effect_request.camera = stack.compile();
    }

    /// What the frame the last [`begin_frame`](Self::begin_frame) opened draws.
    ///
    /// The resolved set, not a layer: every effect in it has survived the
    /// camera's stack, the player's quality clamp, any programmatic override and
    /// the device — which is the one question a test asking "did this frame have
    /// shadows in it" wants answered.
    ///
    /// [`RenderEffects::all`] before the first frame, which is what a renderer
    /// nobody has changed would draw.
    #[must_use]
    pub const fn effects(&self) -> RenderEffects {
        self.frame_effects
    }

    /// What a frame begun **now** would draw: the whole order applied to the
    /// current request.
    ///
    /// [`effects`](Self::effects)' question one frame earlier, and the one a
    /// caller reporting its own configuration wants — a debug panel built at
    /// startup has no frame behind it yet, and printing what the last one drew
    /// would print a default.
    ///
    /// **A debug view takes the antialiasing resolve off** — either tier of it
    /// — whatever the four layers said. Those views are readouts rather than
    /// pictures — a pixel's colour *is* the cluster's projected error or its
    /// DAG level, read back against a legend — and a filter that blends two
    /// clusters' shades invents a ramp position no cluster occupies.
    /// `apps/quarry`'s heatmap and LOD tests are the consumers that count a
    /// frame's distinct colours.
    #[must_use]
    pub fn resolved_effects(&self) -> RenderEffects {
        let resolved = self.effect_request.resolve(self.device_effects);
        if matches!(self.debug_view(), DebugView::Shaded) {
            resolved
        } else {
            // **Both tiers**, because the slot is what a readout cannot have
            // rather than one filter in particular.
            resolved.difference(RenderEffects::ANTIALIASING.union(RenderEffects::CMAA2))
        }
    }

    /// Which tonemap operator the next frame runs:
    /// [`tonemap_curve`](Self::tonemap_curve)'s answer for a shaded frame, and
    /// the clamp for a readout.
    ///
    /// **[`resolved_effects`](Self::resolved_effects)' argument, applied to the
    /// operator instead of to the resolve.** A debug view's pixels *are* data —
    /// an encoded normal, an occlusion channel, a cascade's colour code — and a
    /// curve is a monotone remapping of every one of them. `apps/alcove`'s
    /// `--bent-view` reads a normal back and compares it against the geometry's
    /// own, which under ACES is 49 code values out; the clamp is the identity on
    /// `0..=1`, so it is the operator that leaves a readout readable. A caller
    /// that wants a curved readout has none, deliberately: there is no reading
    /// it would make easier.
    #[must_use]
    pub const fn resolved_tonemap_curve(&self) -> tonemap::TonemapCurve {
        if matches!(self.debug_view(), DebugView::Shaded) {
            self.tonemap_curve
        } else {
            tonemap::TonemapCurve::Clamp
        }
    }

    /// Which effects this **device** permits, which is the fourth layer and
    /// clamps last.
    ///
    /// Every one of them today — see [`ForwardRenderer::device_effects`], which
    /// is where that is argued per effect rather than asserted.
    #[must_use]
    pub const fn device_effects(&self) -> RenderEffects {
        self.device_effects
    }
}
