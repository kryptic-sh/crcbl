//! The scene's sky, atmosphere, fog, water, grass, wind, lights and ground grid.

use super::*;

impl ForwardRenderer {
    /// The lights in the frame **beside the sun**, which
    /// [`begin_frame`](Self::begin_frame) still takes on its own.
    ///
    /// Topic 44's light list, minus its first row: the
    /// sun is row 0 of every frame's list and the ones set here follow it, in
    /// the order given. That order is the one a froxel keeps a prefix of when it
    /// runs out of budget — see [`ForwardRenderer::light_capacity`] and the
    /// overflow counter beside it — so it is a caller's lever and not an
    /// accident.
    ///
    /// The sun keeps a parameter of its own because it is the light that owns
    /// the ambient term and the shadow cascades, neither of which a [`Light`]
    /// has. What it stopped being is a special case in the *shader*, which is
    /// what the list bought.
    ///
    /// Takes effect at the next [`begin_frame`](Self::begin_frame), which is
    /// what uploads the rows.
    ///
    /// # Panics
    ///
    /// If there are more lights than [`ForwardRenderer::light_capacity`] leaves
    /// room for once the sun has its row. Refused rather than truncated: a light
    /// missing from the list is missing from every froxel, and **no counter in
    /// the frame would report it** — the overflow counter counts what a froxel's
    /// budget refused, which is a different number.
    pub fn set_lights(&mut self, lights: &[Light]) {
        assert!(
            lights.len() < self.primary.lights.capacity() as usize,
            "{} lights beside the sun, in a list of {}",
            lights.len(),
            self.primary.lights.capacity()
        );
        self.extra_lights.clear();
        self.extra_lights.extend_from_slice(lights);
    }

    /// Rows the light list holds, the sun's included.
    #[must_use]
    pub const fn light_capacity(&self) -> u32 {
        self.primary.lights.capacity()
    }

    /// This frame's froxel grid, as [`begin_frame`](Self::begin_frame) sized it
    /// from the viewport and the camera.
    ///
    /// Exposed for the reason [`lod_params`](Self::lod_params) is: a test that
    /// wants to know which froxel a point was shaded out of has to use the grid
    /// the frame really used, and re-deriving it would be a second copy of the
    /// arithmetic rather than a reading of the first.
    #[must_use]
    pub const fn grid(&self) -> Grid {
        self.primary.grid
    }

    /// Switches the infinite ground grid on with `style`, or off with [`None`].
    ///
    /// **Off by default.** Every sample and every golden image predates the
    /// grid, so a renderer nobody has called this on records exactly the passes
    /// it always did — see [`crate::grid`] for what the pass is and
    /// [`add_passes`](Self::add_passes) for where in the frame it lands.
    ///
    /// The first `Some` builds the pipeline and the uniform ring; later calls
    /// only replace the style, and a `None` leaves both built. Releasing them
    /// here would mean releasing blocks the frames in flight may still be
    /// reading, so they are released by [`destroy`](Self::destroy) alone — the
    /// one call that already requires an idle device.
    ///
    /// # Errors
    ///
    /// [`HalError`] if the grid's pipeline or its blocks could not be created.
    /// Nothing is left switched on when that happens: the grid stays as it was.
    pub fn set_ground_grid(
        &mut self,
        device: &dyn Device,
        style: Option<GridStyle>,
    ) -> Result<(), HalError> {
        let Some(style) = style else {
            self.ground_grid_on = false;
            return Ok(());
        };
        let grid = match self.ground_grid.as_mut() {
            Some(grid) => grid,
            None => {
                // Built for the tonemap's target and the scene depth, because
                // those are the two attachments the pass is given — see
                // `add_passes`. Both are pipeline state, so a renderer whose
                // target format changed would need a new `Grid`; nothing in this
                // crate changes it after `build`, and `target_format` is kept
                // for exactly that reason.
                let grid = GroundGrid::new(
                    device,
                    self.primary.uniforms.len(),
                    self.target_format,
                    SCENE_DEPTH_FORMAT,
                )?;
                self.ground_grid.insert(grid)
            }
        };
        grid.set_style(style);
        self.ground_grid_on = true;
        Ok(())
    }

    /// How the ground grid is drawn, or [`None`] where it is switched off.
    ///
    /// The read-back half of [`set_ground_grid`](Self::set_ground_grid), and the
    /// observable a test asking "is the grid on" wants: a renderer that built
    /// the grid and then switched it off answers [`None`], because what it draws
    /// is what the question is about.
    #[must_use]
    pub fn ground_grid(&self) -> Option<&GridStyle> {
        self.ground_grid
            .as_ref()
            .filter(|_| self.ground_grid_on)
            .map(GroundGrid::style)
    }

    /// Whether this frame adds [`crate::sky_pass`]'s background pass.
    ///
    /// [`Sky::NONE`] with no atmosphere is the value a renderer nobody called
    /// [`set_sky`](Self::set_sky) or
    /// [`set_atmosphere`](Self::set_atmosphere) on holds, and it is checked
    /// here rather than left to the shader for the reason [`crate::sky_pass`]
    /// gives: a black gradient drawn over [`SCENE_CLEAR`] would *change* those
    /// frames, where adding no pass leaves them exactly as they were.
    pub(super) fn draws_sky(&self) -> bool {
        self.sky != Sky::NONE || self.atmosphere.is_some()
    }

    /// Brings [`Self::sky_view`] up to the sun this frame has, a stripe of rows
    /// per frame.
    ///
    /// Called once per [`Self::begin_frame`]. The comparison is on the
    /// normalised parameters rather than on the [`Atmosphere`] a caller handed
    /// over, so re-setting the same sun spelled a different length is not a
    /// rebuild — and a caller that sets the same value every frame, which is
    /// the ordinary shape of a scene's update, pays the comparison and nothing
    /// else.
    ///
    /// # The first LUT is marched whole; every later one is marched in stripes
    ///
    /// A renderer that has no LUT has no sky to draw, so the first march after
    /// [`set_atmosphere`](Self::set_atmosphere) runs to completion inside this
    /// call and a caller that draws a single frame gets that frame's sky. After
    /// that there is always a finished LUT to show, so a sun that moved starts
    /// a [`SkyViewBuild`] and this steps it [`SKY_VIEW_BUILD_ROWS`] rows per
    /// frame — the frames in between keep drawing the LUT the last completed
    /// march produced, and no frame pays the whole march.
    ///
    /// # A sun that moves again restarts the march rather than finishing it
    ///
    /// The build in flight is kept only while its own sun is still the one the
    /// caller wants; a sun that moved during it is a new build from row zero,
    /// because finishing the old one would swap in a LUT for a sun that is
    /// already wrong and then immediately start marching again. **A sun that
    /// moves every frame therefore never completes a build and goes on showing
    /// the last one it finished** — a sky frozen at the sun it last caught up
    /// with, rather than a sky that stutters at whatever the march last passed.
    /// That is the trade this makes: the frame cost is bounded and the sky
    /// lags, where the whole-march rebuild it replaced had the sky exact and
    /// the frame cost unbounded. A caller that wants the sky exact stops the
    /// sun on a value and leaves it there: the march then completes, and the
    /// frames it takes are `SKY_VIEW_HEIGHT` over [`SKY_VIEW_BUILD_ROWS`].
    ///
    /// **The aerial-perspective LUT is marched in the same steps** — see
    /// [`SkyViewBuild`] — so the air in front of the scene arrives on the same
    /// frame as the sky and lags the sun by the same frames, never a sun apart
    /// from it. A change of [`Atmosphere::km_per_unit`] alone is a new march
    /// on the same terms, since it is part of the parameters compared.
    pub(super) fn refresh_sky_view(&mut self) {
        let Some(atmosphere) = self.atmosphere else {
            self.sky_view = None;
            self.sky_view_build = None;
            return;
        };
        let parameters = atmosphere.parameters();
        if self
            .sky_view
            .as_ref()
            .is_some_and(|presented| presented.parameters == parameters)
        {
            self.sky_view_build = None;
            return;
        }
        if self.sky_view.is_none() {
            self.sky_view_build = None;
            self.sky_view = Some(PresentedSky::new(parameters, SkyView::build(&parameters)));
            return;
        }
        let mut build = match self.sky_view_build.take() {
            Some(build) if build.atmosphere() == parameters => build,
            _ => SkyViewBuild::start(&parameters),
        };
        if build.step(SKY_VIEW_BUILD_ROWS) {
            self.sky_view = Some(PresentedSky::new(parameters, build.finish()));
        } else {
            self.sky_view_build = Some(build);
        }
    }

    /// Sets the exponential height fog the colour pass composites over every
    /// shaded surface.
    ///
    /// Topic 43 §4's cheapest large win: distance
    /// reads as distance, a valley fills while a hilltop stays clear, and it
    /// costs four numbers in a block every pipeline already binds.
    ///
    /// # It adds no pass and cannot fail
    ///
    /// On [`set_normals_view`](Self::set_normals_view)'s terms exactly — two
    /// rows of the frame's uniform block, read by arithmetic in the fragment
    /// stage every device already runs. There is nothing to build, so there is
    /// nothing to refuse and no `supports_` probe beside it.
    ///
    /// # Off is exactly off
    ///
    /// [`Fog::NONE`] is the default and a zero density is an *exact* identity,
    /// not an approximate one: the optical depth is zero, its transmittance is
    /// exactly one, and `mesh.slang` composites as `lit * t + fog * (1 - t)`
    /// rather than as a `lerp`, which at `t == 1` would return
    /// `fog + (lit - fog)` and lose the low bits of an HDR radiance far from
    /// the fog colour. So this feature moves no frame it is not switched on
    /// for.
    ///
    /// # What it does not fog
    ///
    /// The screen-space reflections `ssr_blur.slang` adds **after** this pass,
    /// which arrive unfogged onto an already-fogged surface — see
    /// `docs/backlog/rendering-reflections-gaps.md`. Fog is applied where the
    /// radiance is finished, and the reflection composite is one pass later.
    pub const fn set_fog(&mut self, fog: Fog) {
        self.fog = fog;
    }

    /// Lights the scene with a gradient sky, on top of whatever ambient and
    /// irradiance grid it already has.
    ///
    /// Topic 43 §8's rung. [`Sky`] is three
    /// radiances — zenith, horizon, ground — and what reaches a surface is that
    /// gradient projected onto the L1 basis the probe grid already uses, so a
    /// surface facing up receives the sky and one facing down the ground's
    /// bounce. Three colours, no extra pass.
    ///
    /// # It adds no pass and cannot fail
    ///
    /// On [`set_fog`](Self::set_fog)'s terms exactly — three rows of the
    /// frame's uniform block and three dot products in a fragment stage every
    /// device already runs. Nothing to build, so nothing to refuse and no
    /// `supports_` probe beside it.
    ///
    /// # Off is exactly off
    ///
    /// [`Sky::NONE`] is the default and a black gradient projects to every
    /// coefficient zero — each is a product with a zero factor — so the
    /// fragment stage adds `max(0, 0)` and the ambient sum is the one it was
    /// before this existed, bit for bit.
    ///
    /// # What it does not do
    ///
    /// **Draw anything.** The background is still the scene target's clear
    /// colour, and a scene lit by a sky it cannot see is what this rung leaves
    /// behind until the pass that draws the gradient lands. The environment
    /// `ssr.slang` falls back to on a missed ray is still the probe grid's, so
    /// a mirror under a sky still reflects whatever the probes hold.
    pub const fn set_sky(&mut self, sky: Sky) {
        self.sky = sky;
    }

    /// Replaces the gradient with Hillaire's atmosphere, or `None` to put the
    /// gradient back.
    ///
    /// Topic 43 §8. A frame with an atmosphere takes
    /// it for all three of the things a sky is: the background the sky pass
    /// draws, the L1 ambient term `mesh.slang` adds, and the environment
    /// `ssr.slang` falls back to when a ray hits nothing. The
    /// [`Sky`] a caller may also have set is not read on those frames.
    ///
    /// # What it costs
    ///
    /// **A march on the host, not on the device.** The first
    /// [`begin_frame`](Self::begin_frame) after this is called marches
    /// [`crcbl_shaders::atmosphere::SkyView`] whole, which is tens of
    /// milliseconds of CPU — a renderer with no LUT has no sky, so that one is
    /// paid where it is asked for. Every later move of the sun is marched
    /// [`SKY_VIEW_BUILD_ROWS`] rows per frame with the last finished LUT still
    /// drawn, so no frame after the first pays the whole march;
    /// `refresh_sky_view` is where that is written down, including what a sun
    /// that moves *every* frame gets. A frame whose
    /// sun has not moved costs the comparison that finds nothing to do and
    /// nothing else: the LUT's two projections are cached beside it. The device
    /// pays four buffer loads and a blend, which is what the gradient pays.
    ///
    /// # Off is exactly off
    ///
    /// `None` is the default, and a renderer nobody calls this on writes the
    /// same block, adds the same passes and draws the same frame it did before
    /// this existed — `sky.slang`'s arm is
    /// [`crcbl_shaders::sky::ATMOSPHERE_OFF`], which is exactly zero.
    ///
    /// # What it does not do
    ///
    /// **Draw the sun.** The LUT holds the scattered sky and not the disc, as
    /// the paper's does; the sun itself is the [`DirectionalLight`] the forward
    /// pass already shades with, and pointing the two the same way is the
    /// caller's job.
    ///
    /// **Put the air in front of a surface.** That is the paper's third LUT and
    /// this engine's froxel column, and neither reads this.
    pub fn set_atmosphere(&mut self, atmosphere: Option<Atmosphere>) {
        self.atmosphere = atmosphere;
    }

    /// The bodies of water every view draws — `docs/plan/55-water.md`'s rung 1,
    /// and this crate's `water` module for how.
    ///
    /// Replaces whatever was set before. Each body is meshed here, by
    /// [`crcbl_water::surface_mesh`], and the result is uploaded to each frame
    /// slot as that slot next begins, so the call touches no device and a frame
    /// still in flight keeps the buffers it was submitted with. The first frame
    /// with a body builds each view's water passes — a hitch, cold, on that
    /// frame, which [`prepare_content`](Self::prepare_content) moves under a
    /// loading screen.
    ///
    /// # Off is exactly off
    ///
    /// An empty slice is the default, and a renderer with no bodies records no
    /// water pass at all: the frame it draws is the one it drew before this
    /// existed, bit for bit. Water is content, not a
    /// [`RenderEffects`] bit, on [`set_sky`](Self::set_sky)'s terms.
    ///
    /// # Errors
    ///
    /// [`crcbl_water::BodyError`] for the first body that cannot be meshed —
    /// too few points, a non-finite coordinate, an outline that crosses itself,
    /// a negative coefficient — and then **nothing is replaced**: the bodies set
    /// before this call go on drawing.
    pub fn set_water(
        &mut self,
        bodies: &[crcbl_water::WaterBody],
    ) -> Result<(), crcbl_water::BodyError> {
        self.water.set(bodies)
    }

    /// The bodies of water this renderer draws, as they were last set.
    #[must_use]
    pub fn water(&self) -> &[crcbl_water::WaterBody] {
        self.water.bodies()
    }

    /// The field of grass every view draws — `docs/plan/57-grass.md`'s rungs G1
    /// and G3, and this crate's `grass` module for how.
    ///
    /// Replaces whatever was set before. The field's ground, cover map, blade
    /// table and per-tile blocks are uploaded here, and the buffers a dispatch
    /// writes are created here; a field replaced while a frame is in flight
    /// leaves its resources alive until the ring has come round, so the call is
    /// safe at any point between frames. The field is drawn from the next
    /// [`begin_frame`](Self::begin_frame) on, which builds each view's grass
    /// passes the first time it sees one — a hitch, cold, on that frame, which
    /// [`prepare_content`](Self::prepare_content) moves under a loading screen.
    ///
    /// # Off is exactly off
    ///
    /// [`None`] is the default, and a renderer with no field records no grass
    /// pass at all: the frame it draws is the one it drew before this existed,
    /// bit for bit. Grass is content, not a [`RenderEffects`] bit, on
    /// [`set_water`](Self::set_water)'s terms.
    ///
    /// # Errors
    ///
    /// [`crate::grass::SetError::Field`] for a description the field itself
    /// refuses — no tiles, a zero texel scale, an empty blade table — and then
    /// **nothing is replaced**: the field set before this call goes on drawing.
    /// [`crate::grass::SetError::Hal`] for a seam call that failed, on the same
    /// terms.
    pub fn set_grass(
        &mut self,
        device: &dyn Device,
        queue: QueueHandle,
        field: Option<&crate::grass::GrassField>,
    ) -> Result<(), crate::grass::SetError> {
        self.grass.set(device, queue, field)
    }

    /// The field of grass this renderer draws, as it was last set.
    #[must_use]
    pub fn grass(&self) -> Option<&crate::grass::GrassField> {
        self.grass.field()
    }

    /// Builds every view's water and grass passes for the bodies and the field
    /// set now, so the first frame that draws them does not.
    ///
    /// **Optional, and for a loading screen.** Without it the first frame with
    /// a body or a field builds them — a hitch, cold, on that frame. Called
    /// after [`set_water`](Self::set_water) and
    /// [`set_grass`](Self::set_grass) while a game is still loading, it pays
    /// the same compiles with `service` between them, on
    /// [`with_scene_serviced`](Self::with_scene_serviced)'s terms. A view that
    /// holds a pass already keeps it, and a view made after this call builds
    /// its own on its first frame with them.
    ///
    /// Between frames, on [`create_view`](Self::create_view)'s terms: it
    /// creates objects and records nothing.
    ///
    /// # Errors
    ///
    /// [`HalError`] from the device. The view that failed holds what it held
    /// before; the views before it keep what this call built them, which is
    /// what their next frame would have built.
    pub fn prepare_content(
        &mut self,
        device: &dyn Device,
        service: &mut dyn FnMut(),
    ) -> Result<(), HalError> {
        let water = !self.water.bodies().is_empty();
        let grass = self.grass.field().is_some();
        for view in std::iter::once(&mut self.primary).chain(self.views.iter_mut().flatten()) {
            view.build_content(device, water, grass, service)?;
        }
        Ok(())
    }

    /// The two buffers the grass generation pass writes, or [`None`] for a
    /// renderer with no field.
    ///
    /// What `crcbl`'s `render_e2e` copies back to check the placement blade by
    /// blade and to read each slot's instance count, on
    /// [`froxel_buffers`](Self::froxel_buffers)' terms — see
    /// [`crate::grass::GrassBuffers`] for the layout. They hold whatever the
    /// last frame that generated left there, which for a field nobody has drawn
    /// yet is undefined rather than empty.
    #[must_use]
    pub fn grass_buffers(&self) -> Option<crate::grass::GrassBuffers> {
        self.grass.buffers()
    }

    /// The two authored wind layers `docs/plan/56-wind.md`'s decision 1 names,
    /// as the GPU copy of the field samples them.
    ///
    /// [`None`] restores the calm placeholder: one texel of no deflection and
    /// one of zero intensity, which is what makes a field with no weather set
    /// stand still. A replaced pair waits for the ring exactly as a replaced
    /// field does, and like a field it is drawn from the next `begin_frame` on:
    /// the frame freezes its layers with its field.
    ///
    /// The new pair is uploaded in one batch that is **not waited for**, on
    /// the build's terms: `queue` must be the device's graphics queue, and
    /// the batch's staging is retired by a later `begin_frame`.
    ///
    /// # Errors
    ///
    /// [`crate::grass::WindLayerError`] for a layer that is not four bytes a
    /// texel of the grid it came with, a `queue` that is not the device's
    /// graphics queue, or a seam call that failed.
    pub fn set_wind_layers(
        &mut self,
        device: &dyn Device,
        queue: QueueHandle,
        layers: Option<&crate::grass::WindLayers>,
    ) -> Result<(), crate::grass::WindLayerError> {
        crcbl_frame::require_frame_queue(device, queue, "a forward renderer's wind layers")?;
        let pending = self.grass.set_wind_layers(device, queue, layers)?;
        self.uploads_in_flight.push(pending);
        Ok(())
    }

    /// The wind's uniform block for the frames from here on —
    /// `crcbl_wind::WindField::gpu_params`, which is where the authoritative
    /// `f64` formula is narrowed to `f32`.
    ///
    /// Everything in it is camera-relative or already wrapped, so a caller
    /// writes it once per frame from the field's own state and never from a
    /// world-scale coordinate. The default is a base speed of zero, which is
    /// calm.
    pub const fn set_wind(&mut self, params: crcbl_shaders::wind::WindParams) {
        self.wind = params;
    }

    /// The wind block this renderer writes, as it was last set.
    #[must_use]
    pub const fn wind(&self) -> crcbl_shaders::wind::WindParams {
        self.wind
    }

    /// The atmosphere this renderer draws, if it has one.
    #[must_use]
    pub const fn atmosphere(&self) -> Option<Atmosphere> {
        self.atmosphere
    }
}
