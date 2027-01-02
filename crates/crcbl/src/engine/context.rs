//! The GPU context: its descriptor, the polled open, and the run's `[engine.video]` settings.

#[cfg(not(target_arch = "wasm32"))]
mod capture;
#[cfg(not(target_arch = "wasm32"))]
pub use capture::ScreenshotRequest;

#[cfg(doc)]
use crate::adapter::ADAPTER_ENV_VAR;

use super::*;

#[cfg(not(target_arch = "wasm32"))]
use capture::finish_screenshot;

// ---------------------------------------------------------------------------
// GpuContext
// ---------------------------------------------------------------------------

/// The half of [`GpuContextDesc`] that comes from the command line rather than
/// from the game.
///
/// A game's own `desc` fills in its label and the features its passes need,
/// which are properties of the *game*; which backend to open and how to pace
/// are properties of the **run**, and they arrive together, from the same place,
/// through every bring-up path a sample has. Carried as one value so that the
/// next run-level knob is a field here rather than a fifth parameter threaded
/// through five `Gpu::open`s, five `request_open`s and five
/// [`PolledGpu::request`]s — which is what a second one would have cost.
///
/// [`Common::gpu`](crate::args::Common::gpu) is where a sample gets one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GpuOptions {
    /// Which backend to open, or `None` to let `crcbl::backend`'s table choose.
    pub backend: Option<GpuBackend>,
    /// How presented frames should be paced against the display.
    pub pacing: Pacing,
    /// Whether the run is headless, which decides where its `[engine.video]`
    /// settings come from: see [`SettingsSource::for_run`].
    pub headless: bool,
}

/// What [`GpuContext::open`] should ask the device for.
#[derive(Clone, Copy, Debug)]
pub struct GpuContextDesc<'a> {
    /// The game's name: the debug label for the device and the swapchain, and
    /// — under [`SettingsSource::Platform`] — the directory its settings file
    /// is read from.
    ///
    /// One field for both because they are one fact, and every sample already
    /// passes its own name here. It is the same spelling the samples give
    /// [`crcbl_store::record::Backing::platform`]: a bare lowercase name, which
    /// is what becomes `~/.config/<label>/` on Linux.
    pub label: &'a str,
    /// Which backend to open, or `None` to let `crcbl::backend`'s own table
    /// choose.
    pub backend: Option<GpuBackend>,
    /// Features the device must have. A device without them is an error.
    pub required_features: Features,
    /// Features to enable if present. Absent ones are simply not enabled — ask
    /// the returned [`GpuContext::device`] what it got.
    pub optional_features: Features,
    /// How presented frames are paced against the display.
    ///
    /// The swapchain's present mode comes from this. A game that wants to
    /// change it after start-up calls [`GpuContext::set_pacing`], which rebuilds
    /// the swapchain: the mode is a swapchain property and cannot be edited in
    /// place.
    pub pacing: Pacing,
    /// Where this run's `[engine.video]` quality settings come from.
    ///
    /// Read once, while the context opens; [`GpuContext::effect_request`] is
    /// the answer. Defaults to [`SettingsSource::Platform`], which is what
    /// makes the layer free for every sample and every `crcbl new` scaffold —
    /// none of them names this field.
    pub settings: SettingsSource<'a>,
    /// Which kind of adapter to rank first when nothing names one;
    /// [`PowerPreference::HighPerformance`] by default, because a program on
    /// this crate is a game. [`crate::adapter::rank`] says how the display the
    /// window is on can overrule it.
    pub power_preference: PowerPreference,
    /// The adapter the game names itself, or `None` to rank them.
    /// [`ADAPTER_ENV_VAR`] wins over it.
    pub adapter_pick: Option<AdapterPick<'a>>,
    /// The GPU an earlier run saved from [`GpuContext::gpu_choice`], to open on
    /// again; see [`crate::gpu_choice`]. `None` by default.
    pub gpu_choice: Option<&'a crate::gpu_choice::GpuChoice>,
}

impl Default for GpuContextDesc<'_> {
    fn default() -> Self {
        Self {
            label: "crcbl",
            backend: None,
            // Nothing here needs a feature, and demanding `GPU_DRIVEN` would
            // refuse to run on the lesser devices the capabilities plan
            // (`docs/backends.md`) requires the engine to degrade onto. Ask for
            // everything optionally and branch on what came back.
            // `TIMESTAMP_QUERY` is deliberately not part of `GPU_DRIVEN` —
            // browsers may lack it — so the per-pass timers have to be asked
            // for by name.
            required_features: Features::empty(),
            // `PRESENT_FEEDBACK` is asked for here because `acquire` already
            // calls `wait_until_presented` every frame: a device that has the
            // capability and was never asked for it answers that call
            // immediately forever, and the closed loop is dead code nothing can
            // reach. `PRESENT_TIMING` is the same argument for the same reason:
            // `submit_and_present` calls `display_timing` every frame, and
            // unasked-for it answers `Unknown` forever, so the engine would
            // report every panel as unreadable and never negotiate the
            // extension chain that could have told it otherwise. Optional like
            // the rest — neither is in `GPU_DRIVEN`, and a device without them just
            // keeps the open-loop frame limiter and the `Unknown` cadence.
            // `MESH_SHADER` is named beside the bundle rather than inside it.
            // The GPU-driven rendering plan (`docs/rendering.md`) makes it the
            // primary geometry path, so a capable device has to be *asked* —
            // but it is a selector axis of its own and `GPU_DRIVEN` is the
            // data-layout one, and a device that folded them together would
            // refuse mesh-less hardware over a flag it does not need. Optional,
            // so a device without it degrades to an indirect tail and draws the
            // same frame: `crcbl/tests/render_e2e.rs` compares the two paths
            // per scene, and `crcbl-vk`'s
            // `every_geometry_path_draws_the_same_frame` compares all three.
            optional_features: Features::GPU_DRIVEN
                | Features::MESH_SHADER
                | Features::TIMESTAMP_QUERY
                // What `PassTimers` counts each pass's work with when
                // `CRCBL_PASS_STATISTICS=1` asks; a device without it times
                // passes and counts nothing.
                | Features::PIPELINE_STATISTICS_QUERY
                // What a profiler capture reads to put its GPU passes on the
                // CPU's timeline; a device without it keeps them apart.
                | Features::GPU_CLOCK
                | Features::DEBUG_MARKERS
                | Features::PRESENT_FEEDBACK
                | Features::PRESENT_TIMING
                // What `ForwardRenderer::anisotropy_for` reads: a device opened
                // without it samples the page isotropically on hardware that
                // could do better, and the frame says nothing about the omission.
                | Features::SAMPLER_ANISOTROPY
                // What lets the renderer's indirect tails draw a range of buckets
                // per call rather than a bind and a call per bucket — Vulkan
                // only, and a device without it draws the same frame.
                | Features::DRAW_INDEX,
            pacing: Pacing::default(),
            settings: SettingsSource::default(),
            power_preference: PowerPreference::HighPerformance,
            adapter_pick: None,
            gpu_choice: None,
        }
    }
}

impl From<GpuOptions> for GpuContextDesc<'_> {
    /// The defaults, with the run's own fields filled in.
    ///
    /// Written for `..GpuContextDesc::from(gpu)` at the end of a game's struct
    /// literal: the label and the feature set above it are the game's, and
    /// everything the command line had a say in comes from here — including
    /// whether the player's settings file is read at all, which a headless run
    /// must not do.
    fn from(gpu: GpuOptions) -> Self {
        Self {
            backend: gpu.backend,
            pacing: gpu.pacing,
            settings: SettingsSource::for_run(gpu.headless),
            ..Self::default()
        }
    }
}

/// The engine's GPU side: a [`Presenter`] and what a game needs on top of it.
///
/// The device, the swapchain, the frame ring, the pacing and the adapter walk
/// are the presenter's, in `crcbl-app`, where a program that draws only a UI
/// reaches them without the engine. What this adds is the engine's: the
/// player's `[engine.video]` settings, read while the context opens and handed
/// to the renderer as [`effect_request`](Self::effect_request), and
/// `--screenshot`, which rides the presenter's submit.
///
/// Nothing in this struct names a backend. [`GpuContext::open`] asks
/// `crcbl::backend::open_backend` for one **by value** and everything after
/// it is `dyn Instance` / `dyn Device` — which is what made the swap from the
/// null backend to `crcbl-vk` a change to one argument.
#[derive(Debug)]
pub struct GpuContext {
    presenter: Presenter,
    /// Presents that actually happened, which is what a `--screenshot` frame
    /// number counts against.
    ///
    /// Not the presenter's submission count: that one counts *submissions*,
    /// and a frame whose present reported the swapchain out of date was
    /// submitted and reached nothing. The two differ only on a surface that
    /// reconfigures, which is a surface `--screenshot` refuses to finish on —
    /// but counting the right thing is cheaper than the comment explaining why
    /// the wrong one happens to work.
    #[cfg(not(target_arch = "wasm32"))]
    presented: u64,
    /// The frame this run was asked to write out, until it has been written.
    #[cfg(not(target_arch = "wasm32"))]
    screenshot: Option<ScreenshotRequest>,
    /// What `[engine.video]` said when this context opened, from
    /// [`GpuContextDesc::settings`].
    ///
    /// Read once rather than per frame: a settings file the player edits mid-run
    /// is not something a frame should notice, and a settings *screen* applies
    /// its rows through the renderer's own request. See
    /// [`GpuContext::effect_request`] and [`GpuContext::render_scale`].
    video: VideoSettings,
}

/// A [`GpuContext`] being opened, one poll at a time.
///
/// From [`GpuContext::request_open`]. Poll it until it yields; see
/// [`crcbl_hal::device`] for why start-up is shaped this way rather than
/// blocking, and [`crate::backend`] for the instance half of it.
///
/// Dropping one mid-flight abandons the open. The surface, if one was already
/// created, is destroyed with the instance — the same teardown obligation
/// [`GpuContext::destroy`] discharges, except that no swapchain exists yet.
#[derive(Debug)]
pub struct PendingGpuContext {
    pub(super) presenter: PendingPresenter,
    /// The `[engine.video]` read, done when the open was *started* rather than
    /// when it finishes: it touches storage, and a browser drives the polls
    /// below from a frame callback that has no time for one.
    pub(super) video: VideoSettings,
}

impl PendingGpuContext {
    /// Advances the open. `Ok(None)` means "not yet, poll again next frame".
    ///
    /// # Errors
    ///
    /// [`GpuError`] if no backend opened, if the backend exposes no adapter, no
    /// graphics queue or no surface format, if
    /// [`ADAPTER_ENV_VAR`] names an adapter that is not here or cannot present
    /// (see [`GpuContext::open`]), or if any HAL call failed. Polling
    /// after the context was handed over is a caller bug and reports
    /// [`GpuError::Unusable`].
    pub fn poll(&mut self) -> Result<Option<GpuContext>, GpuError> {
        Ok(self
            .presenter
            .poll()?
            .map(|presenter| GpuContext::wrap(presenter, self.video)))
    }

    /// Polls until the context arrives — the loop behind [`GpuContext::open`]
    /// and [`GpuContext::open_offscreen`].
    pub(super) fn block(mut self) -> Result<GpuContext, GpuError> {
        loop {
            if let Some(context) = self.poll()? {
                return Ok(context);
            }
            std::thread::yield_now();
        }
    }
}

impl GpuContextDesc<'_> {
    /// The presenter's half of this desc, with the settings it names already
    /// read: the pacing is `[engine.video] present_mode` where the game left
    /// it on [`Pacing::Auto`] (see [`SettingsSource`]), and the adapter pin is
    /// `pin`.
    fn presenter<'a>(&'a self, pin: Option<&'a str>) -> PresenterDesc<'a> {
        PresenterDesc {
            label: self.label,
            backend: self.backend,
            adapter_pin: pin,
            adapter_pick: self.adapter_pick,
            power_preference: self.power_preference,
            transparency: Transparency::Required,
            required_features: self.required_features,
            optional_features: self.optional_features,
            pacing: self.settings.pacing(self.label, self.pacing),
            frames_in_flight: FRAMES_IN_FLIGHT,
            gpu_choice: self.gpu_choice,
        }
    }
}

impl GpuContext {
    /// A context over `presenter`, with the video settings read at the start
    /// of its open.
    const fn wrap(presenter: Presenter, video: VideoSettings) -> Self {
        Self {
            presenter,
            #[cfg(not(target_arch = "wasm32"))]
            presented: 0,
            #[cfg(not(target_arch = "wasm32"))]
            screenshot: None,
            video,
        }
    }

    /// Creates an instance, a surface for `window`, a device and a swapchain.
    ///
    /// `extent` must come from the window system — call this only after the
    /// first configure, because a swapchain needs a size and an unconfigured
    /// window does not have one.
    ///
    /// # This one blocks, and on `wasm32` that is a hang
    ///
    /// It spins on [`request_open`](Self::request_open) until the device
    /// arrives. In a browser the promise behind that device is resolved by the
    /// event loop this call is *inside*, so it would never complete — which is
    /// why `crcbl::backend::open`, `Instance::create_device` and
    /// `Presenter::open` do not exist on `wasm32` at all.
    ///
    /// This one still does: the blocking start-up of the samples, such as
    /// `apps/breakout`'s through
    /// [`impl_polled_bundle!`](crate::impl_polled_bundle), is compiled for
    /// `wasm32` too, so taking it away means gating those with it. **Browser
    /// code must call [`request_open`](Self::request_open).** See this crate's
    /// `backend` module docs for the compile-error-over-run-time-error rule
    /// this is the single exception to.
    ///
    /// # Which adapter
    ///
    /// [`crate::adapter::choose`] decides. With [`ADAPTER_ENV_VAR`] and
    /// [`GpuContextDesc::adapter_pick`] unset, every adapter is walked in
    /// [`crate::adapter::rank`]'s order for
    /// [`GpuContextDesc::power_preference`] and the first that can present to
    /// the window is taken — a GPU that cannot present is stepped past. With
    /// either set, only the adapter it names is tried, and one that cannot
    /// present fails the open with [`GpuError::AdapterPin`] rather than
    /// falling back to an adapter nobody named. The start-up log line says
    /// which adapter was taken and what chose it.
    /// [`open_offscreen`](Self::open_offscreen) and
    /// [`request_open`](Self::request_open) choose the same way.
    ///
    /// # Errors
    ///
    /// [`GpuError`] if no backend opened, if the backend exposes no adapter, no
    /// graphics queue or no surface format, if [`ADAPTER_ENV_VAR`] names an
    /// adapter that is not here or cannot present, or if any HAL call fails.
    pub fn open<S: Shell + ?Sized>(
        shell: &S,
        window: WindowId,
        extent: (u32, u32),
        desc: &GpuContextDesc<'_>,
    ) -> Result<Self, GpuError> {
        Self::request_open(shell, window, extent, desc)?.block()
    }

    /// The same context with no window behind it, at `extent`.
    ///
    /// [`SurfaceTarget::Offscreen`](crcbl_hal::SurfaceTarget) is a target every
    /// backend implements and none of them dereferences, so this needs no shell,
    /// no display server and no `unsafe` from the caller — the obligation
    /// [`open`](Self::open) carries about a window outliving its surface is
    /// vacuous when there is no window. Frames are acquired, submitted and
    /// "presented" exactly as they are on a window; a present to an offscreen
    /// ring simply returns the image to the ring.
    ///
    /// What it is for is rendering with nothing to render *into*: a golden frame
    /// in a test, a thumbnail from a headless job, an application asserting its
    /// own scene draws before it has a shell. Read a frame back with
    /// [`crcbl_hal::Device::request_readback`] rather
    /// than looking at it.
    ///
    /// Blocking, like [`open`](Self::open), and for the same reason it is not
    /// the browser's entry point — there is no offscreen browser context to
    /// open, so no non-blocking twin exists.
    ///
    /// # Errors
    ///
    /// [`GpuError`] on everything [`open`](Self::open) reports it for, minus the
    /// window: no backend, no adapter, no device, no swapchain.
    pub fn open_offscreen(extent: (u32, u32), desc: &GpuContextDesc<'_>) -> Result<Self, GpuError> {
        let pin = crate::adapter::pin();
        let presenter = Presenter::request_open_offscreen(extent, &desc.presenter(pin.as_deref()))?;
        PendingGpuContext {
            presenter,
            video: desc.settings.video(desc.label),
        }
        .block()
    }

    /// Starts opening the instance, surface, device and swapchain, without
    /// blocking.
    ///
    /// The non-blocking form of [`open`](Self::open), and the only one a browser
    /// can use: both halves of start-up that a browser defers — adapter
    /// enumeration and `requestDevice` — are promises there. Poll the returned
    /// [`PendingGpuContext`] once per rAF frame until it yields.
    ///
    /// The window must stay alive from this call until the context is destroyed,
    /// which is the same obligation [`open`](Self::open) already carries; the
    /// surface is created part-way through, once an instance exists.
    ///
    /// # Errors
    ///
    /// [`GpuError`] if the registry has no such backend or the window went away
    /// before its surface could be described. Everything else is reported from
    /// [`PendingGpuContext::poll`].
    pub fn request_open<S: Shell + ?Sized>(
        shell: &S,
        window: WindowId,
        extent: (u32, u32),
        desc: &GpuContextDesc<'_>,
    ) -> Result<PendingGpuContext, GpuError> {
        // [`crate::adapter::pin`], read when the open was started for the same
        // reason as the video settings below.
        let pin = crate::adapter::pin();
        let presenter =
            Presenter::request_open(shell, window, extent, &desc.presenter(pin.as_deref()))?;
        Ok(PendingGpuContext {
            presenter,
            video: desc.settings.video(desc.label),
        })
    }

    /// The device, for building renderers and recording work.
    #[must_use]
    pub fn device(&self) -> &dyn Device {
        self.presenter.device()
    }

    /// The device, shared, for a renderer built on a worker thread while this
    /// context keeps presenting; see [`Presenter::shared_device`] for what the
    /// clone does and does not keep alive.
    #[must_use]
    pub fn shared_device(&self) -> std::sync::Arc<dyn Device> {
        self.presenter.shared_device()
    }

    /// The choice of the adapter this context opened on, to save and give
    /// back as [`GpuContextDesc::gpu_choice`]; see
    /// [`Presenter::gpu_choice`].
    #[must_use]
    pub fn gpu_choice(&self) -> &crate::gpu_choice::GpuChoice {
        self.presenter.gpu_choice()
    }

    /// What became of [`GpuContextDesc::gpu_choice`]; see
    /// [`Presenter::gpu_choice_outcome`].
    #[must_use]
    pub fn gpu_choice_outcome(&self) -> &crate::gpu_choice::ChoiceOutcome {
        self.presenter.gpu_choice_outcome()
    }

    /// What chose this context's adapter over any saved choice, whether or not
    /// one was given; see [`Presenter::gpu_choice_overridden`].
    #[must_use]
    pub fn gpu_choice_overridden(&self) -> Option<&'static str> {
        self.presenter.gpu_choice_overridden()
    }

    /// The swapchain everything renders into, for a caller that wants the
    /// seam's present-feedback calls directly — `Device::wait_until_presented`
    /// is how a frame is held for the display.
    #[must_use]
    pub const fn swapchain(&self) -> SwapchainHandle {
        self.presenter.swapchain()
    }

    /// The adapter this context opened its device on — see
    /// [`Presenter::adapter`].
    ///
    /// `None` only if the adapter list changed under the context, which no
    /// backend does while a device is open.
    #[must_use]
    pub fn adapter(&self) -> Option<crcbl_hal::AdapterInfo> {
        self.presenter.adapter()
    }

    /// The graphics queue everything is submitted to.
    #[must_use]
    pub const fn queue(&self) -> QueueHandle {
        self.presenter.queue()
    }

    /// The format the swapchain was created with — what a pipeline rendering
    /// into it has to name.
    #[must_use]
    pub const fn format(&self) -> Format {
        self.presenter.format()
    }

    /// The swapchain's current size — the one it was **configured** at.
    #[must_use]
    pub const fn extent(&self) -> (u32, u32) {
        self.presenter.extent()
    }

    /// What the player's `[engine.video]` section allowed, read while this
    /// context opened.
    ///
    /// [`RenderEffects::all`] for a run whose player has said nothing, which is
    /// every run under [`SettingsSource::None`] and every player who has not
    /// written a settings file. This layer only clamps downward, so this is a
    /// *ceiling*, never a request — see [`EffectRequest::video`].
    #[must_use]
    pub const fn video_effects(&self) -> RenderEffects {
        self.video.effects
    }

    /// What fraction of the caller's extent the player asked to draw at, read
    /// while this context opened.
    ///
    /// `1.0` for a run whose player has said nothing, which is the whole
    /// extent and no upscale pass at all. [`Loop::new`] hands it to
    /// [`ForwardRenderer::set_render_scale`](crcbl_render::ForwardRenderer::set_render_scale)
    /// through [`GameGpu::apply_video`] before the first frame, and that is
    /// where the bound this shares with it is enforced.
    ///
    /// **Not on [`GpuContext::effect_request`]**, because that carries
    /// [`RenderEffects`] bits and a scale is not one: the request answers which
    /// passes may run, and this answers how big their target is.
    #[must_use]
    pub const fn render_scale(&self) -> f32 {
        self.video.render_scale
    }

    /// Which antialiasing tier the player picked, read while this context
    /// opened.
    ///
    /// [`None`] for a run whose player has said nothing, which leaves the
    /// resolve slot to the view's own stack. **Unlike
    /// [`video_effects`](Self::video_effects) this is not a ceiling**: it
    /// replaces the slot rather than clamping it, because the frame has one
    /// resolve and a player picking a different filter is not asking for less
    /// of one — see [`crate::settings::antialiasing`].
    #[must_use]
    pub const fn antialiasing(&self) -> Option<crcbl_render::Antialiasing> {
        self.video.antialiasing
    }

    /// The anisotropy the player asked the base-colour page to be sampled
    /// with, read while this context opened.
    ///
    /// [`DEFAULT_ANISOTROPY`](crcbl_render::DEFAULT_ANISOTROPY) for a run whose
    /// player has said nothing, which is the sampler a renderer builds on its
    /// own. [`Loop::new`] hands it to
    /// [`ForwardRenderer::set_anisotropy`](crcbl_render::ForwardRenderer::set_anisotropy)
    /// through [`GameGpu::apply_video`] before the first frame, and its clamp
    /// to the device's ceiling is the bound this layer's range stops short of
    /// — see [`crate::settings::anisotropic_filtering`].
    ///
    /// **Not on [`GpuContext::effect_request`]**, for
    /// [`render_scale`](Self::render_scale)'s reason.
    #[must_use]
    pub const fn anisotropic_filtering(&self) -> f32 {
        self.video.anisotropic_filtering
    }

    /// The whole `[engine.video]` section this context read while opening.
    ///
    /// The narrow accessors beside it — [`video_effects`](Self::video_effects),
    /// [`antialiasing`](Self::antialiasing),
    /// [`render_scale`](Self::render_scale),
    /// [`anisotropic_filtering`](Self::anisotropic_filtering),
    /// [`frame_limit`](Self::frame_limit) — are what a caller wanting one key
    /// uses. This is for a caller that has to carry the section somewhere
    /// else, which is [`GameGpu::video`] and through it the loop.
    #[must_use]
    pub const fn video(&self) -> &VideoSettings {
        &self.video
    }

    /// `asked` held under the ceiling the player's `[engine.video]` section
    /// put on the frame rate, read while this context opened.
    ///
    /// `asked` unchanged for a run whose player has said nothing, and for one
    /// whose file asks for no cap — the two are the same answer, because this
    /// layer may only clamp downward.
    ///
    /// **It takes the game's limit rather than answering on its own**, unlike
    /// every other reader on this type: a ceiling is only meaningful against
    /// the value it caps, and the value is the game's. The caller is whoever
    /// builds the [`LoopConfig`], which on the sample path is
    /// [`Common::loop_config`](crate::args::Common::loop_config) followed by
    /// [`Loop::clock_source_mut`] for a change made mid-run.
    ///
    /// ```ignore
    /// let mut config = args.loop_config();
    /// config.limit = ctx.frame_limit(config.limit);
    /// ```
    #[must_use]
    pub const fn frame_limit(&self, asked: FrameLimit) -> FrameLimit {
        asked.clamped_to(self.video.frame_limit)
    }

    /// The effect request a renderer built on this context should start from.
    ///
    /// ```ignore
    /// let mut renderer =
    ///     ForwardRenderer::with_scene(ctx.device(), ctx.queue(), ctx.format(), &scene)?;
    /// renderer.set_effect_request(ctx.effect_request());
    /// ```
    ///
    /// The two `[engine.video]` layers filled in — the effect clamp and the
    /// antialiasing tier — and the other two left at their defaults, because
    /// they are not this context's to answer: the camera layer belongs to the
    /// view the renderer draws — a render-to-texture monitor wants a different
    /// one from the frame it hangs in, from this one device — and the
    /// programmatic layer is whatever the game decides later. A caller with an
    /// opinion about either writes
    /// `EffectRequest { camera, ..ctx.effect_request() }`.
    #[must_use]
    pub fn effect_request(&self) -> EffectRequest {
        EffectRequest {
            video: self.video.effects,
            antialiasing: self.video.antialiasing,
            ..EffectRequest::default()
        }
    }

    /// What the caller asked for, [`Pacing::Auto`] included — see
    /// [`Presenter::pacing`].
    #[must_use]
    pub const fn pacing(&self) -> Pacing {
        self.presenter.pacing()
    }

    /// What is actually pacing the frames. Never [`Pacing::Auto`].
    ///
    /// [`Presenter::effective_pacing`] says when the display is asked and what
    /// that observation can and cannot see.
    #[must_use]
    pub const fn effective_pacing(&self) -> Pacing {
        self.presenter.effective_pacing()
    }

    /// Changes how presented frames are paced, mid-run — see
    /// [`Presenter::set_pacing`], which rebuilds the swapchain only when the
    /// present mode moves.
    ///
    /// # Errors
    ///
    /// [`GpuError`] if the swapchain could not be rebuilt, with the request,
    /// the effective pacing and the swapchain's mode rolled back together.
    pub fn set_pacing(&mut self, pacing: Pacing) -> Result<(), GpuError> {
        Ok(self.presenter.set_pacing(pacing)?)
    }

    /// [`set_pacing`](Self::set_pacing), answering the pacing asked before
    /// and the pacing in force after — the old one again where the rebuild
    /// failed.
    ///
    /// What a settings screen holds a present-mode change with: it cannot keep
    /// a mode the swapchain refused, so it is told which one it got. The
    /// failure is logged here rather than returned because it is already
    /// answered — the rollback is the landed value, and a screen shows it.
    pub fn switch_pacing(&mut self, pacing: Pacing) -> crate::settings::Landed<Pacing> {
        let previous = self.pacing();
        if let Err(error) = self.set_pacing(pacing) {
            log::warn!(
                "gpu: could not present with {} pacing ({error}); still on {}",
                pacing.name(),
                previous.name(),
            );
        }
        crate::settings::Landed {
            previous,
            landed: self.pacing(),
        }
    }

    /// Acquires the next swapchain image, or reconfigures and says so — see
    /// [`Presenter::acquire`].
    ///
    /// `Ok(None)` means skip this frame and try the next one: the swapchain
    /// was out of date and has been reconfigured, or the window has not asked
    /// for this frame yet ([`frame_due`](Self::frame_due) is `false`, and the
    /// frame is [`FrameOutcome::Held`]). [`Loop`] asks before it calls a
    /// bundle's frame, so a bundle it hosts only meets the first.
    ///
    /// # Errors
    ///
    /// [`GpuError`] for anything except a swapchain that has merely gone out of
    /// date, which is handled here.
    pub fn acquire(&mut self) -> Result<Option<AcquiredFrame>, GpuError> {
        Ok(self.presenter.acquire()?)
    }

    /// Asks the shell for a [`FrameReady`](ShellEvent::FrameReady) for this
    /// context's window, to pace the frame about to be presented — see
    /// [`Presenter::request_frame`]. Nothing happens on an offscreen ring,
    /// which has no window to ask for.
    ///
    /// [`Loop`] calls it before every frame it hands a bundle, on a shell
    /// with [`ShellCaps::FRAME_CALLBACK`](crcbl_shell::ShellCaps::FRAME_CALLBACK),
    /// and feeds [`observe`](Self::observe) every event it pumps; see
    /// [`GameGpu::presenting_context`].
    ///
    /// # Errors
    ///
    /// [`ShellError::InvalidWindow`] if the window has gone away.
    pub fn request_frame<S: Shell + ?Sized>(&mut self, shell: &mut S) -> Result<(), ShellError> {
        self.presenter.request_frame(shell)
    }

    /// Reads one shell event for the answer to a
    /// [`request_frame`](Self::request_frame) — see [`Presenter::observe`].
    pub fn observe(&mut self, event: &ShellEvent) {
        self.presenter.observe(event);
    }

    /// Whether the window has asked for the next frame: `false` from a
    /// present that carried a [`request_frame`](Self::request_frame) until
    /// [`observe`](Self::observe) sees its answer — see
    /// [`Presenter::frame_due`].
    #[must_use]
    pub const fn frame_due(&self) -> bool {
        self.presenter.frame_due()
    }

    /// Submits `command_buffer` for `acquired`, presents it, and retires the
    /// oldest command buffer once its submission has completed.
    ///
    /// On the `--screenshot` frame the copy out of the presented image rides
    /// in the same batch and is written to its file after the present — see
    /// `set_screenshot`, named rather than linked because it does not exist in
    /// a browser build.
    ///
    /// `command_buffer` is this context's from this call on, whatever it
    /// returns: a frame that cannot be submitted destroys it.
    ///
    /// # Errors
    ///
    /// [`GpuError`] if the submit, the present or the retire failed. A present
    /// that reports the swapchain out of date is not an error: it reconfigures
    /// and reports [`FrameOutcome::Reconfigured`].
    pub fn submit_and_present(
        &mut self,
        acquired: &AcquiredFrame,
        command_buffer: CommandBufferHandle,
    ) -> Result<FrameOutcome, GpuError> {
        #[cfg(not(target_arch = "wasm32"))]
        {
            // Before the submit, because the copy has to ride in the *same*
            // batch as the frame that drew it — see `begin_screenshot`.
            let mut capture = match self.begin_screenshot(acquired) {
                Ok(capture) => capture,
                Err(error) => {
                    // Handed over, and it never reaches the presenter.
                    self.presenter
                        .device()
                        .destroy_command_buffer(command_buffer);
                    return Err(error);
                }
            };
            let also = capture.as_ref().map(|capture| capture.commands);
            let format = self.presenter.format();
            let (presented, screenshot) = (&mut self.presented, &mut self.screenshot);
            let result = self.presenter.submit_and_present_with(
                acquired,
                command_buffer,
                also.as_slice(),
                |device, outcome| match outcome {
                    // A `--screenshot` frame that never reached anything is a
                    // file the caller asked for and will not get, so it stops
                    // the run rather than being retried on the next frame: the
                    // retry would silently move the picture to a later frame
                    // than the one that was asked for. Unreachable through the
                    // flag itself — it implies `--headless`, and an offscreen
                    // ring has no compositor to go out of date against — which
                    // is exactly why it is an error and not a code path with
                    // its own recovery.
                    FrameOutcome::Reconfigured if capture.is_some() => Err(GpuError::Screenshot(
                        "the swapchain went out of date on the frame that was to be written".into(),
                    )),
                    FrameOutcome::Reconfigured => Ok(()),
                    // Never handed over: a held frame acquired nothing, so it
                    // reaches no present to run this after.
                    FrameOutcome::Held => Ok(()),
                    FrameOutcome::Presented => {
                        *presented += 1;
                        match capture.take() {
                            Some(capture) => finish_screenshot(device, format, screenshot, capture),
                            None => Ok(()),
                        }
                    }
                },
            );
            // Still here where the frame failed before its copy was read.
            if let Some(capture) = capture {
                capture.discard(self.presenter.device());
            }
            result
        }
        #[cfg(target_arch = "wasm32")]
        {
            Ok(self
                .presenter
                .submit_and_present(acquired, command_buffer)?)
        }
    }

    /// Waits for and destroys command buffers until at most `keep` are in
    /// flight — see [`Presenter::retire_to`].
    ///
    /// # Errors
    ///
    /// [`GpuError`] if waiting failed, and [`GpuError::Unusable`] if a wait
    /// completed without being satisfied.
    pub fn retire_to(&mut self, keep: usize) -> Result<(), GpuError> {
        Ok(self.presenter.retire_to(keep)?)
    }

    /// Resizes the swapchain to `extent`.
    ///
    /// # Errors
    ///
    /// [`GpuError`] if the reconfigure failed. A zero extent is *not* an error
    /// — a minimized window reports one, and the swapchain is left alone.
    pub fn resize(&mut self, extent: (u32, u32)) -> Result<(), GpuError> {
        Ok(self.presenter.resize(extent)?)
    }

    /// Waits for the device to go idle and retires everything still in flight.
    ///
    /// Call this before destroying anything the app owns — renderers, pools,
    /// timers — and [`GpuContext::destroy`] afterwards.
    ///
    /// # Errors
    ///
    /// [`GpuError`] if waiting failed.
    pub fn drain(&mut self) -> Result<(), GpuError> {
        Ok(self.presenter.drain()?)
    }

    /// Tears the swapchain and the surface down, in the order the seam
    /// requires. The device must already be idle — call [`GpuContext::drain`]
    /// and release the app's own objects first.
    ///
    /// # Errors
    ///
    /// [`GpuError`] if a final wait failed, or if the device had an
    /// out-of-band error left to report.
    pub fn destroy(self) -> Result<(), GpuError> {
        Ok(self.presenter.destroy()?)
    }
}
