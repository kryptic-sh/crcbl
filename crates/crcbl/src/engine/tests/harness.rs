//! Shared fixtures and helpers for the engine's unit tests.

use super::super::*;

/// A headless shell with one window, so the tests below drive `observe`
/// through the **real** event path rather than through hand-built structs.
///
/// `ShellEvent::Key` carries a device id, an event time, a scancode and a
/// keysym that only a backend can supply; a test that filled them in by
/// hand would be asserting against its own idea of an event.
pub(super) fn shell() -> (crcbl_shell::HeadlessShell, WindowId) {
    let mut shell = crcbl_shell::HeadlessShell::new();
    let window = shell
        .create_window(&crcbl_shell::WindowDesc::default())
        .expect("headless always creates a window");
    (shell, window)
}

thread_local! {
    /// How many device requests [`FakeGpu`] has been asked for.
    pub(super) static REQUESTS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    /// Whether the next [`FakeGpu`] request should fail.
    pub(super) static REQUESTS_FAIL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// What the last [`FakeGpu`] request was asked to open.
    pub(super) static REQUESTED: std::cell::Cell<GpuOptions> =
        const { std::cell::Cell::new(GpuOptions { backend: None, pacing: Pacing::Auto, headless: false }) };
}

/// A [`PolledGpu`] that arrives after a set number of polls.
///
/// A real bundle needs a driver; what these tests are about is the order the
/// engine does things in, which a fake observes better than a device can —
/// it can count the requests.
#[derive(Debug)]
pub(super) struct FakeGpu {
    pub(super) extent: (u32, u32),
    pub(super) atlas: crcbl_ui::FontAtlas,
    /// The UI geometry the last frame handed over.
    pub(super) draw_list: crcbl_ui::draw_list::DrawList,
    /// The menu art, registered into an atlas nothing uploads — a skin's
    /// images are coordinates, and the loop's tests read the draw list.
    pub(super) menu_skin: crcbl_ui::menu::MenuSkin,
    /// Frames recorded and presented.
    pub(super) frames: u32,
    /// What [`GameGpu::timings`] answers. `None` is a device with no
    /// timestamp queries, which is what a fake is unless a test says
    /// otherwise.
    pub(super) timings: Option<crcbl_render::FrameTimings>,
    /// What the last [`GameGpu::frame`] recorded.
    ///
    /// Derived from the draw list that frame was handed rather than set by a
    /// test, so it is a number that **moves when the frame's content moves**
    /// — which is what an assertion about a counter has to be written
    /// against. A fake whose counters were a constant would pass every test
    /// a counter wired to a constant also passes.
    pub(super) counters: crcbl_render::FrameCounters,
    /// The extent this fake held each time [`GameGpu::frame`] was called,
    /// in order.
    ///
    /// Recorded rather than merely overwritten because the claim it serves
    /// is about *order*: a resize that reached the GPU after the frame it
    /// belongs to leaves the same final extent behind as one that reached it
    /// before, and only the per-frame record tells the two apart.
    pub(super) frame_extents: Vec<(u32, u32)>,
    /// What [`GameGpu::video`] answers — the player's file, as a bundle
    /// that opened a device would have read it.
    ///
    /// Settable so a test can put a ceiling in it: this fake is the only
    /// way the loop's own application of `[engine.video]` can be exercised
    /// at all, since a real `GpuContext` needs a device.
    pub(super) video: crate::settings::VideoSettings,
    /// Whether [`GameGpu::set_debug_view`] answers
    /// [`Unsupported`](crate::settings::Unsupported) instead of recording.
    ///
    /// A bundle with no renderer — `apps/options`, `apps/hud` — and what
    /// [`Loop::apply_debug_view`]'s answer to one is asserted against.
    /// [`BareGpu`] says the *default body* refuses; nothing but this can say
    /// what the loop does when it does.
    pub(super) refuse_views: bool,
    /// Every `[engine.video]` section [`GameGpu::apply_video`] was handed,
    /// in order.
    ///
    /// This fake **does** implement that seam, unlike
    /// [`GameGpu::set_debug_view`]: it is the only way to see that
    /// [`Loop::drain_console`] reached the bundle at all, and a drain that
    /// called nothing leaves exactly the same state behind as one that
    /// called a body answering `Unsupported`. [`BareGpu`] is what keeps the
    /// trait's own default under test.
    pub(super) applied_video: Vec<crate::settings::VideoSettings>,
    /// Every view [`GameGpu::set_debug_view`] was handed, in order.
    ///
    /// A list rather than the last one, for
    /// [`Self::frame_extents`]' reason: what
    /// [`Loop::apply_debug_view`] claims is that a view reaches the bundle
    /// **on the frame it moved and on no other**, and a fake that kept only
    /// the newest could not tell that from one written every frame.
    pub(super) applied_views: Vec<crcbl_render::DebugView>,
    /// The pacing this fake's swapchain presents with.
    pub(super) pacing: Pacing,
    /// Every pacing [`GameGpu::set_pacing`] was asked for, in order, so a
    /// revert can be seen to reach the swapchain.
    pub(super) pacings_asked: Vec<Pacing>,
    /// A context over the null device that each frame really presents
    /// through, when a test gives it one — what
    /// [`GameGpu::presenting_context`] answers, and the only way the
    /// loop's frame requests reach a presenter whose gate can close.
    /// `None`, the default, presents nothing and is never gated.
    pub(super) context: Option<GpuContext>,
    /// A forward renderer on the null device that
    /// [`GameGpu::apply_video`] also hands its section to, through
    /// [`crate::settings::apply_video_to`] — the body every sample's
    /// forward calls — when a test gives it one. The only way a loop test
    /// can see what that body does to the process beside recording the
    /// section. `None`, the default, records and nothing else.
    pub(super) renderer: Option<NullRenderer>,
}

/// A [`crcbl_render::ForwardRenderer`] and the null device it was built
/// on, for [`FakeGpu::renderer`].
#[derive(Debug)]
pub(super) struct NullRenderer {
    pub(super) device: Box<dyn Device>,
    pub(super) renderer: crcbl_render::ForwardRenderer,
}

impl NullRenderer {
    pub(super) fn new() -> Self {
        use crcbl_hal::Instance as _;
        let instance = crcbl_hal::null::NullInstance::gpu_driven();
        let adapter = instance.adapters().remove(0);
        let device = instance
            .create_device(&crcbl_hal::DeviceDesc::for_adapter(adapter.id))
            .expect("the null backend always opens");
        let queue = device
            .queue(crcbl_hal::QueueKind::Graphics)
            .expect("always present");
        let renderer = crcbl_render::ForwardRenderer::new(
            device.as_ref(),
            queue,
            crcbl_hal::Format::Rgba8UnormSrgb,
        )
        .expect("the null backend accepts every descriptor");
        Self { device, renderer }
    }
}

impl FakeGpu {
    pub(super) fn at(extent: (u32, u32)) -> Self {
        Self {
            extent,
            atlas: crcbl_ui::FontAtlas::built_in(),
            draw_list: crcbl_ui::draw_list::DrawList::new(),
            menu_skin: crcbl_render::menu_skin(&mut crcbl_ui::ImageAtlas::new())
                .expect("the menu art fits an empty atlas"),
            frames: 0,
            timings: None,
            counters: crcbl_render::FrameCounters::default(),
            frame_extents: Vec::new(),
            video: crate::settings::VideoSettings::unrestricted(),
            refuse_views: false,
            applied_video: Vec::new(),
            applied_views: Vec::new(),
            pacing: Pacing::Auto,
            pacings_asked: Vec::new(),
            context: None,
            renderer: None,
        }
    }

    /// The same fake, presenting every frame through `context`.
    pub(super) fn presenting(context: GpuContext) -> Self {
        let extent = context.extent();
        Self {
            context: Some(context),
            ..Self::at(extent)
        }
    }

    /// The same fake, under a player who capped the frame rate.
    pub(super) fn capped_at(extent: (u32, u32), ceiling: FrameLimit) -> Self {
        Self {
            video: crate::settings::VideoSettings {
                frame_limit: ceiling,
                ..crate::settings::VideoSettings::unrestricted()
            },
            ..Self::at(extent)
        }
    }
}

pub(super) struct FakePending {
    polls_left: u32,
    extent: (u32, u32),
}

impl PolledGpu for FakeGpu {
    type Pending = FakePending;

    type Context = ();

    fn request<S: Shell + ?Sized>(
        _shell: &S,
        _window: WindowId,
        extent: (u32, u32),
        gpu: GpuOptions,
        (): Self::Context,
    ) -> Result<Self::Pending, GpuError> {
        REQUESTS.with(|n| n.set(n.get() + 1));
        REQUESTED.with(|options| options.set(gpu));
        if REQUESTS_FAIL.with(std::cell::Cell::get) {
            return Err(GpuError::Unusable("the fixture refused"));
        }
        Ok(FakePending {
            polls_left: 1,
            extent,
        })
    }

    fn poll_pending(pending: &mut Self::Pending) -> Result<Option<Self>, GpuError> {
        if pending.polls_left > 0 {
            pending.polls_left -= 1;
            return Ok(None);
        }
        Ok(Some(FakeGpu::at(pending.extent)))
    }
}

impl GpuSurface for FakeGpu {
    fn extent(&self) -> (u32, u32) {
        self.extent
    }

    fn resize(&mut self, extent: (u32, u32)) -> Result<(), GpuError> {
        self.extent = extent;
        match &mut self.context {
            Some(context) => context.resize(extent),
            None => Ok(()),
        }
    }
}

/// The frame half, so the same fake can be booted *and* hosted.
///
/// A device would answer none of what the loop's tests ask — whether a menu
/// was handed over, what geometry the frame ended with — and would refuse to
/// open at all on a machine with no GPU, which is every CI runner the
/// headless jobs use.
impl GameGpu for FakeGpu {
    fn atlas(&self) -> &crcbl_ui::FontAtlas {
        &self.atlas
    }

    fn menu_skin(&self) -> &crcbl_ui::menu::MenuSkin {
        &self.menu_skin
    }

    fn take_draw_list(&mut self, list: &mut crcbl_ui::draw_list::DrawList) {
        std::mem::swap(&mut self.draw_list, list);
    }

    fn video(&self) -> &crate::settings::VideoSettings {
        &self.video
    }

    fn timings(&self) -> Option<&crcbl_render::FrameTimings> {
        self.timings.as_ref()
    }

    fn counters(&self) -> crcbl_render::FrameCounters {
        self.counters
    }

    fn apply_video(
        &mut self,
        video: &crate::settings::VideoSettings,
    ) -> Result<(), crate::settings::Unsupported> {
        self.applied_video.push(*video);
        match &mut self.renderer {
            Some(held) => {
                crate::settings::apply_video_to(&mut held.renderer, held.device.as_ref(), video)
            }
            None => Ok(()),
        }
    }

    fn set_debug_view(
        &mut self,
        view: crcbl_render::DebugView,
    ) -> Result<(), crate::settings::Unsupported> {
        if self.refuse_views {
            return Err(crate::settings::Unsupported);
        }
        self.applied_views.push(view);
        Ok(())
    }

    fn set_pacing(
        &mut self,
        pacing: Pacing,
    ) -> Result<crate::settings::Landed<Pacing>, crate::settings::Unsupported> {
        self.pacings_asked.push(pacing);
        let previous = std::mem::replace(&mut self.pacing, pacing);
        Ok(crate::settings::Landed {
            previous,
            landed: pacing,
        })
    }

    fn frame(&mut self) -> Result<FrameOutcome, GpuError> {
        self.frames += 1;
        self.frame_extents.push(self.extent);
        // One draw for the whole list, one instance per command in it, and
        // two triangles a command — a stand-in for the real renderers'
        // arithmetic whose only job is to be a function of what the frame
        // was actually handed.
        let commands = self.draw_list.len() as u64;
        self.counters = crcbl_render::FrameCounters {
            draws: u64::from(!self.draw_list.is_empty()),
            instances: commands,
            drawn: Some(commands),
            triangles: Some(commands * 2),
            clusters: Some(0),
            cull_frame: None,
        };
        match &mut self.context {
            Some(context) => null_frame(context),
            None => Ok(FrameOutcome::Presented),
        }
    }

    fn presenting_context(&mut self) -> Option<&mut GpuContext> {
        self.context.as_mut()
    }

    fn destroy(self) -> Result<(), GpuError> {
        if let Some(held) = self.renderer {
            held.renderer.destroy(held.device.as_ref());
        }
        self.context.map_or(Ok(()), GpuContext::destroy)
    }
}

/// A bundle that overrides neither video seam — `apps/options`' and
/// `apps/hud`'s shape, and what puts [`GameGpu`]'s own defaults under test
/// now that [`FakeGpu`] forwards [`GameGpu::apply_video`] so the console
/// drain can be seen.
///
/// Every other method is [`FakeGpu`]'s, forwarded, because a second fake
/// frame would be a second thing to keep in step with the first.
#[derive(Debug)]
pub(super) struct BareGpu(pub(super) FakeGpu);

impl GpuSurface for BareGpu {
    fn extent(&self) -> (u32, u32) {
        self.0.extent()
    }

    fn resize(&mut self, extent: (u32, u32)) -> Result<(), GpuError> {
        self.0.resize(extent)
    }
}

impl GameGpu for BareGpu {
    fn atlas(&self) -> &crcbl_ui::FontAtlas {
        self.0.atlas()
    }

    fn menu_skin(&self) -> &crcbl_ui::menu::MenuSkin {
        self.0.menu_skin()
    }

    fn take_draw_list(&mut self, list: &mut crcbl_ui::draw_list::DrawList) {
        self.0.take_draw_list(list);
    }

    fn video(&self) -> &crate::settings::VideoSettings {
        self.0.video()
    }

    fn timings(&self) -> Option<&crcbl_render::FrameTimings> {
        self.0.timings()
    }

    fn counters(&self) -> crcbl_render::FrameCounters {
        self.0.counters()
    }

    fn frame(&mut self) -> Result<FrameOutcome, GpuError> {
        self.0.frame()
    }

    fn destroy(self) -> Result<(), GpuError> {
        self.0.destroy()
    }
}

/// A game action, for the menu-action tests.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Serve {
    Launch,
}

/// The two states a `MenuPump` is tested in.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Panel {
    None,
    Shown,
}

/// A set with the panel **shown**, which is what makes `activate` and the
/// selection moves real — a `MenuSet` with nothing shown answers `None` to
/// everything, and a test built on one passes without the menu doing a thing.
pub(super) fn menus() -> crcbl_ui::menu::MenuSet<Panel> {
    let mut set = crcbl_ui::menu::MenuSet::new(
        Panel::None,
        vec![(
            Panel::Shown,
            crcbl_ui::menu::Menu::new(
                "PAUSED",
                vec![
                    crcbl_ui::menu::MenuItem::new(1, "RESUME", "ESC"),
                    crcbl_ui::menu::MenuItem::new(2, "QUIT", "Q"),
                ],
            ),
        )],
    );
    set.show(Panel::Shown);
    set
}

// ---- resize and device loss, injected -----------------------------------

/// A real [`GpuContext`] on the null backend, and the recorder that decides
/// when its device misbehaves.
///
/// By hand rather than through the registry for the reason the tests above
/// spell out one by one: the point is to *hold* the recorder. The window is
/// handed back with it because it outlives the context and still has to be
/// destroyed.
pub(super) fn null_context(
    label: &str,
    pacing: Pacing,
) -> (
    crcbl_shell::HeadlessShell,
    WindowId,
    crcbl_hal::null::Recorder,
    GpuContext,
) {
    null_context_with(
        crcbl_hal::null::NullInstance::gpu_driven(),
        label,
        pacing,
        Features::empty(),
    )
}

/// The same, on an adapter the caller chose and asking for `optional` on top
/// of nothing.
///
/// Which adapter and which features are one question, not two: the device
/// gets a capability only where the adapter has it *and* the open asked for
/// it, so a test that wants one has to say both, and saying only one is the
/// silent way to end up asserting against a device that never had it.
pub(super) fn null_context_with(
    instance: crcbl_hal::null::NullInstance,
    label: &str,
    pacing: Pacing,
    optional: Features,
) -> (
    crcbl_shell::HeadlessShell,
    WindowId,
    crcbl_hal::null::Recorder,
    GpuContext,
) {
    use crcbl_hal::null::Recorder;

    let (mut shell, window) = shell();
    let mut shell_events = 0;
    let extent =
        wait_for_configure(&mut shell, window, &mut |_| shell_events += 1).expect("configured");

    let recorder = Recorder::new();
    let presenter = Presenter::request_open_on(
        Box::new(instance.with_recorder(recorder.clone())),
        &shell,
        window,
        extent,
        &PresenterDesc {
            label,
            optional_features: optional,
            pacing,
            frames_in_flight: FRAMES_IN_FLIGHT,
            ..PresenterDesc::default()
        },
    )
    .expect("the null backend opens everywhere");
    let gpu = PendingGpuContext {
        presenter,
        // A unit test is a run with no player: reading whoever's real
        // settings file would make this suite's answer depend on the
        // machine it ran on.
        video: VideoSettings::unrestricted(),
    }
    .block()
    .expect("the null backend cannot fail here");
    (shell, window, recorder, gpu)
}

/// One frame on a null context, shaped like every sample's `draw`: acquire,
/// an empty command buffer, submit and present — with `Ok(None)` from
/// `acquire` reported as [`FrameOutcome::Reconfigured`], which is what
/// `apps/bare` and its four siblings all do with it.
pub(super) fn null_frame(gpu: &mut GpuContext) -> Result<FrameOutcome, GpuError> {
    let Some(acquired) = gpu.acquire()? else {
        return Ok(FrameOutcome::Reconfigured);
    };
    let encoder = gpu
        .device()
        .create_command_encoder(&crcbl_hal::CommandEncoderDesc {
            label: Some("null frame"),
            queue: gpu.queue(),
        });
    let command_buffer = encoder.finish()?;
    gpu.submit_and_present(&acquired, command_buffer)
}

/// How many swapchain rebuilds the recorder saw.
pub(super) fn reconfigures(recorder: &crcbl_hal::null::Recorder) -> usize {
    recorder
        .events()
        .iter()
        .filter(|event| matches!(event, crcbl_hal::null::Event::Reconfigured { .. }))
        .count()
}

/// How many presents actually reached the swapchain.
pub(super) fn presents(recorder: &crcbl_hal::null::Recorder) -> usize {
    recorder
        .events()
        .iter()
        .filter(|event| matches!(event, crcbl_hal::null::Event::Presented { .. }))
        .count()
}

/// How many of the pacing waits the recorder saw had lapsed.
pub(super) fn timed_out_waits(recorder: &crcbl_hal::null::Recorder) -> usize {
    recorder
        .events()
        .iter()
        .filter(|event| {
            matches!(
                event,
                crcbl_hal::null::Event::PresentWaited {
                    timed_out: true,
                    ..
                }
            )
        })
        .count()
}

// ---- the engine-owned loop ---------------------------------------------

/// Which menu the fixture game shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum FakeMenu {
    /// Being played: no menu at all, and so no entry in the set.
    #[default]
    None,
    /// Not served yet.
    Start,
    /// The loop has stopped advancing the simulation.
    Paused,
}

/// The widget carrying [`Serve::Launch`], numbered where a game's ids start.
pub(super) const SERVE_ID: crcbl_ui::WidgetId = FIRST_GAME_ID;

/// The key `Serve::Launch` fires, so the button reaches the simulation the
/// same way the keyboard does rather than reaching past it.
pub(super) const SERVE_KEY: crcbl_core::input::KeyCode = crcbl_core::input::KeyCode::Space;

/// What [`HostedGame::cursor`] answers, defaulting to the hook's own
/// default.
///
/// A newtype rather than a bare `Option<CursorIcon>` because that type's
/// `Default` is `None`, which is *hidden* — so a derived default would have
/// every other test in this module quietly hiding the cursor, and the one
/// test below could not tell a working hook from that.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct WantedCursor(pub(super) Option<CursorIcon>);

impl Default for WantedCursor {
    fn default() -> Self {
        Self(Some(CursorIcon::Default))
    }
}

/// The action `bind` moves, and the key it is declared on.
pub(super) const SERVE_ACTION: &str = "serve";

/// The fixture's action map, with one button action on [`SERVE_KEY`].
///
/// A newtype for [`WantedCursor`]'s reason: `ActionMap`'s own `Default` is
/// an *empty* map, so a derived default would give this game no actions at
/// all and every `bind` check would be about a map that declares nothing.
#[derive(Debug)]
pub(super) struct FakeActions(pub(super) crate::input::ActionMap);

impl Default for FakeActions {
    fn default() -> Self {
        let mut actions = crate::input::ActionMap::new();
        actions.declare(crate::input::ActionDecl {
            name: SERVE_ACTION.to_owned(),
            kind: crate::input::ActionKind::Button,
            bindings: vec![crate::input::Binding::Key(SERVE_KEY)],
        });
        Self(actions)
    }
}

/// A game with no simulation in it, which records what the loop asked of it.
#[derive(Debug, Default)]
pub(super) struct FakeGame {
    pub(super) ticks: u64,
    /// Every key the loop forwarded, in order.
    pub(super) keys: Vec<(crcbl_core::input::KeyCode, bool)>,
    /// Every contact the loop forwarded, in order.
    pub(super) touches: Vec<TouchUpdate>,
    /// Every pointer update the loop forwarded, in order.
    pub(super) pointers: Vec<PointerUpdate>,
    /// Every non-primary button edge the loop forwarded, in order.
    pub(super) buttons: Vec<(crcbl_core::input::PointerButton, bool)>,
    /// Every scroll the loop forwarded, in order.
    pub(super) scrolls: Vec<crcbl_core::input::ScrollDelta>,
    /// Every dropped file the loop forwarded, in order.
    pub(super) dropped: Vec<PathBuf>,
    /// Every committed text the loop forwarded, in order.
    pub(super) texts: Vec<String>,
    /// Every pad event the loop forwarded, in order.
    pub(super) pads: Vec<crate::input::GamepadEvent>,
    /// What each `draw` was told about its frame.
    pub(super) draws: Vec<FrameInfo>,
    /// Whether the ball has been served.
    pub(super) served: bool,
    /// A frame limit a settings screen asked for, taken by the loop.
    pub(super) pending_limit: Option<FrameLimit>,
    /// A confirm key a settings row asked for, taken by the loop.
    pub(super) pending_change: Option<(String, crcbl_console::Value)>,
    /// A pause an on-screen control asked for, taken by the loop.
    pub(super) pending_pause: bool,
    /// A focus loss only the game could see, taken by the loop.
    pub(super) pending_focus_loss: bool,
    /// The Steam this game lends the loop, when a test gives it one.
    #[cfg(all(
        feature = "steam",
        target_pointer_width = "64",
        any(target_os = "linux", target_os = "windows", target_os = "macos")
    ))]
    pub(super) steam: Option<super::steam_limb::ScriptedSteam>,
    /// Every Steam event the loop handed over, in order.
    #[cfg(all(
        feature = "steam",
        target_pointer_width = "64",
        any(target_os = "linux", target_os = "windows", target_os = "macos")
    ))]
    pub(super) steam_events: Vec<crate::steam::SteamEvent>,
    /// What [`HostedGame::pointer_mode`] answers, so a test can change this
    /// game's mind between frames.
    pub(super) wanted_pointer: PointerMode,
    /// What [`HostedGame::cursor`] answers, for the same reason.
    pub(super) wanted_cursor: WantedCursor,
    /// The map `bind` rebinds, fed by every key the loop forwards.
    pub(super) actions: FakeActions,
    /// Whether this game hands the map over at all, so the check that the
    /// console says so has a game that does not — which is every `apps/*`
    /// today.
    pub(super) hides_actions: bool,
    /// The mixer a console gain write has to reach, so the drain has a
    /// *running* gain stage to be read back off rather than a settings key.
    pub(super) mixer: FakeMixer,
    /// Whether this game hands the mixer over at all, for
    /// [`FakeGame::hides_actions`]' reason.
    pub(super) hides_mixer: bool,
    /// The settings stack this game hands the loop, standing in for a
    /// sample with a settings screen.
    ///
    /// `None` — the default — is every sample but `apps/options`, and is
    /// what leaves the loop opening a stack of its own.
    pub(super) settings: Option<crate::settings::SharedSettings>,
    /// The scale this game draws its HUD at, when a test gives it one.
    pub(super) ui_scale: Option<f32>,
    /// Every simulation set the loop handed over, as its line, in order.
    pub(super) sim_sets: Vec<String>,
    /// Whether this game refuses them, so the loop's printing of a
    /// refusal has a game that gives one.
    pub(super) refuses_sim_sets: bool,
    /// Every save the loop handed this game's save path, in order.
    pub(super) saves: Vec<crate::save::SaveRequest>,
    /// What the save path answers instead of a save that landed, when a
    /// test gives it a failure to surface.
    pub(super) save_failure: Option<crate::save::SaveFailure>,
    /// Every reason the loop told this game its run was ending for.
    pub(super) exits: Vec<ExitReason>,
    /// What [`HostedGame::captures_input`] answers, so a test can stand
    /// in for a rebind screen listening for its input.
    pub(super) captures: bool,
}

/// The fixture's mixer.
///
/// A newtype because [`crcbl_audio::mixer::Mixer`] implements no `Debug` and
/// [`FakeGame`] derives one; `Default` is the mixer's own, every bus at
/// unity.
#[derive(Default)]
pub(super) struct FakeMixer(pub(super) crcbl_audio::mixer::Mixer);

impl core::fmt::Debug for FakeMixer {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("FakeMixer")
    }
}

/// This game's own summary: the shared half, plus a count only it kept.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct FakeSummary {
    pub(super) run: RunSummary,
    /// The game's own tally, which must agree with `run.ticks`.
    pub(super) ticks_the_game_counted: u64,
    /// What [`HostedGame::exiting`] had been told by the time the summary
    /// was taken.
    pub(super) exits_before_summary: Vec<ExitReason>,
}

impl HostedGame for FakeGame {
    type Error = core::convert::Infallible;
    type Gpu = FakeGpu;
    type MenuKind = FakeMenu;
    type MenuAction = Serve;
    type Summary = FakeSummary;

    const NAME: &'static str = "fake";

    /// One command of the game's own, so the gather's third table is not
    /// always `EMPTY` under test — see
    /// `a_games_own_console_table_is_reachable_by_name`.
    ///
    /// Built through [`crcbl_console::ConCommand::new`] rather than
    /// `concommand!` on purpose: `tests/console_table.rs` reads this file
    /// for that macro and holds every declaration it finds to
    /// [`crate::console_table`], and a fake game's command is not the
    /// crate's.
    fn console_table() -> crcbl_console::Table {
        fn run(
            cx: &mut crcbl_console::Context<'_>,
            _args: &[&str],
        ) -> Result<(), crcbl_console::Fault> {
            cx.print("the fake game served");
            Ok(())
        }
        static SERVE: crcbl_console::ConCommand =
            crcbl_console::ConCommand::new("fake_serve", "Serve, from the game's table.", run);
        static COMMANDS: &[&crcbl_console::ConCommand] = &[&SERVE];
        // A simulation variable, so a typed set has a seam to reach.
        static RATE: crcbl_console::ConVar = crcbl_console::ConVar::new_float(
            "fake_rate",
            "A rate the fake simulation reads.",
            crcbl_console::Flags::SIM,
            0.0,
            4.0,
            1.0,
        );
        static VARS: &[&crcbl_console::ConVar] = &[&RATE];
        crcbl_console::Table::new(VARS, &[], COMMANDS)
    }

    fn submit_sim_set(&mut self, set: crcbl_console::SimSet) -> Result<(), crcbl_console::Fault> {
        if self.refuses_sim_sets {
            return Err(crcbl_console::Fault::new("the fake game takes no sets"));
        }
        self.sim_sets.push(set.to_string());
        Ok(())
    }

    /// Records the request, and answers a save of `fake.crb` — or of the
    /// named slot's file beside it — at this game's tick, unless a test
    /// gave it a failure.
    fn save(
        &mut self,
        request: crate::save::SaveRequest,
    ) -> Result<crate::save::Saved, crate::save::SaveFailure> {
        let file = request.file_name("fake.crb");
        self.saves.push(request);
        match &self.save_failure {
            Some(failure) => Err(failure.clone()),
            None => Ok(crate::save::Saved {
                file,
                tick: crcbl_core::TickId::from_raw(self.ticks),
                playtime_secs: 0.0,
                bytes: 1,
                summary: "the fake run".to_owned(),
            }),
        }
    }

    fn menus() -> crcbl_ui::menu::MenuSet<FakeMenu> {
        use crcbl_ui::menu::{Menu, MenuItem, MenuSet};
        MenuSet::new(
            FakeMenu::None,
            vec![
                (
                    FakeMenu::Start,
                    Menu::new("FAKE", vec![MenuItem::new(SERVE_ID, "PLAY", "SPACE")]),
                ),
                // The loop's own panel, whose rows below RESUME are what
                // a selection move has somewhere to go to.
                (FakeMenu::Paused, crate::engine::pause_menu()),
            ],
        )
    }

    fn tick(&mut self, _gpu: &mut FakeGpu, _tick_dt: f64) {
        self.ticks += 1;
    }

    fn key_event(&mut self, key: crcbl_core::input::KeyCode, pressed: bool) {
        if key == SERVE_KEY && pressed {
            self.served = true;
        }
        // Fed the raw key, exactly as a real game feeds its map — which is
        // what makes a rebind observable here: `serve` fires on whatever
        // key the map says, and on no other.
        self.actions.0.key_event(key, pressed);
        self.keys.push((key, pressed));
    }

    fn actions(&mut self) -> Option<&mut crate::input::ActionMap> {
        (!self.hides_actions).then_some(&mut self.actions.0)
    }

    fn settings(&self) -> Option<crate::settings::SharedSettings> {
        self.settings.clone()
    }

    fn set_bus_gain(
        &mut self,
        bus: crcbl_audio::mixer::Bus,
        gain: f32,
    ) -> Result<(), crate::settings::Unsupported> {
        if self.hides_mixer {
            return Err(crate::settings::Unsupported);
        }
        self.mixer.0.set_bus_gain(bus, gain);
        Ok(())
    }

    fn touch_event(&mut self, touch: TouchUpdate) {
        self.touches.push(touch);
    }

    fn pointer_event(&mut self, pointer: PointerUpdate) {
        self.pointers.push(pointer);
    }

    fn button_event(&mut self, button: crcbl_core::input::PointerButton, pressed: bool) {
        self.buttons.push((button, pressed));
    }

    fn wheel_event(&mut self, delta: crcbl_core::input::ScrollDelta) {
        self.scrolls.push(delta);
    }

    fn dropped_file(&mut self, path: &Path) {
        self.dropped.push(path.to_path_buf());
    }

    fn text_event(&mut self, text: &str) {
        self.texts.push(text.to_string());
    }

    /// Fed straight into the map, as `key_event` feeds keys.
    fn gamepad_event(&mut self, event: &crate::input::GamepadEvent) {
        self.actions.0.gamepad_event(event);
        self.pads.push(*event);
    }

    fn pointer_mode(&self) -> PointerMode {
        self.wanted_pointer
    }

    fn captures_input(&self) -> bool {
        self.captures
    }

    fn cursor(&self) -> Option<CursorIcon> {
        self.wanted_cursor.0
    }

    /// Asserts rather than ignores: the loop promises never to ask about an
    /// id it owns, and a game that answered one would be re-pointing the
    /// resume button at itself.
    fn menu_action(id: crcbl_ui::WidgetId) -> Option<Serve> {
        assert!(
            id >= FIRST_GAME_ID,
            "the loop asked the game about the reserved id {id}",
        );
        (id == SERVE_ID).then_some(Serve::Launch)
    }

    fn apply(&mut self, action: Serve) {
        match action {
            // Press and release together, because serving is an *edge*: a
            // press with no release leaves the action held for the run.
            Serve::Launch => {
                self.key_event(SERVE_KEY, true);
                self.key_event(SERVE_KEY, false);
            }
        }
    }

    fn menu_kind(
        &mut self,
        _menus: &mut crcbl_ui::menu::MenuSet<FakeMenu>,
        paused: bool,
    ) -> FakeMenu {
        if paused {
            FakeMenu::Paused
        } else if self.served {
            FakeMenu::None
        } else {
            FakeMenu::Start
        }
    }

    fn draw(
        &mut self,
        _gpu: &mut FakeGpu,
        draw_list: &mut crcbl_ui::draw_list::DrawList,
        frame: FrameInfo,
    ) {
        self.draws.push(frame);
        if let Some(scale) = self.ui_scale {
            draw_list.set_scale(scale);
        }
        // Stands in for a HUD, so a test can tell the game's geometry from
        // the menu's.
        draw_list.rect(
            glam::Vec2::ZERO,
            glam::Vec2::new(8.0, 8.0),
            [1.0, 1.0, 1.0, 1.0],
        );
    }

    fn take_pending_frame_limit(&mut self) -> Option<FrameLimit> {
        self.pending_limit.take()
    }

    fn take_pending_change(&mut self) -> Option<(String, crcbl_console::Value)> {
        self.pending_change.take()
    }

    fn take_pending_pause(&mut self) -> bool {
        std::mem::take(&mut self.pending_pause)
    }

    fn take_pending_focus_loss(&mut self) -> bool {
        std::mem::take(&mut self.pending_focus_loss)
    }

    #[cfg(all(
        feature = "steam",
        target_pointer_width = "64",
        any(target_os = "linux", target_os = "windows", target_os = "macos")
    ))]
    fn steam(&mut self) -> Option<&mut dyn SteamSource> {
        self.steam
            .as_mut()
            .map(|steam| steam as &mut dyn SteamSource)
    }

    #[cfg(all(
        feature = "steam",
        target_pointer_width = "64",
        any(target_os = "linux", target_os = "windows", target_os = "macos")
    ))]
    fn steam_event(&mut self, event: &crate::steam::SteamEvent) {
        self.steam_events.push(event.clone());
    }

    fn exiting(&mut self, exit: ExitReason) {
        self.exits.push(exit);
    }

    fn summary(&self, run: RunSummary) -> FakeSummary {
        FakeSummary {
            run,
            ticks_the_game_counted: self.ticks,
            exits_before_summary: self.exits.clone(),
        }
    }

    fn log_summary(summary: &FakeSummary) {
        log::info!("fake: {} frames", summary.run.frames);
    }
}

/// What a headless test wants: no idling, and a budget only when asked for.
pub(super) const fn hosted_config(frames: Option<u64>) -> LoopConfig {
    LoopConfig {
        tick_hz: 60,
        frames,
        debug_overlay: false,
        windowed: false,
        limit: FrameLimit::fps(FrameLimit::DEFAULT_FPS),
        exec: Vec::new(),
    }
}

/// A loop hosting [`FakeGame`] on a headless shell.
///
/// [`Booted`] is built by hand rather than through [`PolledBoot`] because
/// what these tests are about is the frame, not the handshake — the boot
/// tests above own that.
pub(super) fn hosted(frames: Option<u64>) -> Loop<crcbl_shell::HeadlessShell, FakeGame> {
    hosted_on(&crcbl_shell::WindowDesc::default(), frames)
}

/// The same, hosting a fixture built by the caller.
///
/// What the settings-seam checks need: a game that hands its own stack over
/// is a different `FakeGame`, and every other field of it is the default.
pub(super) fn hosted_game(game: FakeGame) -> Loop<crcbl_shell::HeadlessShell, FakeGame> {
    hosted_with(&crcbl_shell::WindowDesc::default(), None, game)
}

/// The same, on a window described by `desc`.
///
/// Split out for the drop test and nothing else: a window that never asked
/// for drops is refused one by the shell, so the two halves of that test
/// differ by exactly this argument.
pub(super) fn hosted_on(
    desc: &crcbl_shell::WindowDesc<'_>,
    frames: Option<u64>,
) -> Loop<crcbl_shell::HeadlessShell, FakeGame> {
    hosted_with(desc, frames, FakeGame::default())
}

/// The one place a fixture loop is assembled.
pub(super) fn hosted_with(
    desc: &crcbl_shell::WindowDesc<'_>,
    frames: Option<u64>,
    game: FakeGame,
) -> Loop<crcbl_shell::HeadlessShell, FakeGame> {
    let mut shell = crcbl_shell::HeadlessShell::new();
    let window = shell
        .create_window(desc)
        .expect("headless always creates a window");
    Loop::new(
        Booted {
            shell: Box::new(shell),
            window,
            gpu: FakeGpu::at((640, 480)),
            clock_source: Clock::new(true),
            events: 0,
        },
        game,
        hosted_config(frames),
    )
}

/// The focus-loss check, for any `cause` that reports one before the next
/// frame: the held key comes up through the game's key path, the loop
/// pauses, and a second loss while paused leaves it paused. Shared with
/// the Steam overlay's check (`steam_limb`), which is the same loss from
/// another cause.
pub(super) fn a_focus_loss_releases_held_keys_and_pauses(
    mut engine: Loop<crcbl_shell::HeadlessShell, FakeGame>,
    cause: impl Fn(&mut Loop<crcbl_shell::HeadlessShell, FakeGame>),
) {
    let window = engine.window;
    engine
        .shell_mut()
        .key_press(window, SERVE_KEY)
        .expect("the window is live");
    step(&mut engine);
    assert_eq!(engine.held_keys(), [SERVE_KEY]);
    assert!(!engine.is_paused());

    cause(&mut engine);
    step(&mut engine);
    assert!(engine.is_paused(), "the reported focus loss did not pause");
    assert_eq!(
        engine.game.keys.last().copied(),
        Some((SERVE_KEY, false)),
        "the held key was not released to the game: {:?}",
        engine.game.keys,
    );
    assert!(engine.held_keys().is_empty());

    cause(&mut engine);
    step(&mut engine);
    assert!(engine.is_paused(), "a second report toggled the pause off");
}

// -- the pad pump --------------------------------------------------------

/// A pad source a test scripts: what is queued is reported on the next
/// poll, once. Cloned so the test keeps a handle after the loop owns it.
#[derive(Clone, Debug, Default)]
pub(super) struct ScriptedPads(std::rc::Rc<std::cell::RefCell<Vec<crate::input::GamepadEvent>>>);

impl ScriptedPads {
    pub(super) fn send(&self, event: crate::input::GamepadEvent) {
        self.0.borrow_mut().push(event);
    }
}

impl PadSource for ScriptedPads {
    fn poll(&mut self, emit: &mut dyn FnMut(crate::input::GamepadEvent)) {
        for event in self.0.borrow_mut().drain(..) {
            emit(event);
        }
    }
}

/// The scripted pad's id.
pub(super) const PAD: crate::input::GamepadId = crate::input::GamepadId(1);

/// Gives `engine` a scripted pad source and hands back the script.
pub(super) fn scripted_pads(engine: &mut Hosted) -> ScriptedPads {
    let pads = ScriptedPads::default();
    engine.set_pad_source(Some(Box::new(pads.clone())));
    pads
}

/// [`PAD`] holding `buttons`, sticks centred.
pub(super) fn pad_holding(buttons: &[crate::input::PadButton]) -> crate::input::GamepadEvent {
    crate::input::GamepadEvent::State {
        id: PAD,
        snapshot: crate::input::GamepadSnapshot {
            buttons: buttons.iter().copied().collect(),
            ..crate::input::GamepadSnapshot::neutral(crate::input::PadKind::Xbox)
        },
    }
}

/// [`PAD`] with its left stick at `y`, +Y up, and nothing held.
pub(super) fn pad_stick_y(y: f32) -> crate::input::GamepadEvent {
    let mut snapshot = crate::input::GamepadSnapshot::neutral(crate::input::PadKind::Xbox);
    snapshot.axes[crate::input::PadAxis::LeftY as usize] = y;
    crate::input::GamepadEvent::State { id: PAD, snapshot }
}

/// Declares `pad_jump` on South in the fixture's own map.
pub(super) fn declare_pad_jump(engine: &mut Hosted) {
    engine
        .game_mut()
        .actions
        .0
        .declare(crate::input::ActionDecl {
            name: "pad_jump".to_owned(),
            kind: crate::input::ActionKind::Button,
            // A button the `ui` context does not bind, so the pause panel
            // a focus loss opens claims none of its presses.
            bindings: vec![crate::input::Binding::PadButton(
                crate::input::PadButton::West,
            )],
        });
}

// -- a finger on a menu ---------------------------------------------------

/// Posts one contact and runs a frame.
pub(super) fn finger(
    engine: &mut Loop<crcbl_shell::HeadlessShell, FakeGame>,
    contact: u32,
    phase: crcbl_core::input::TouchPhase,
    at: glam::Vec2,
) {
    let window = engine.window();
    engine
        .shell_mut()
        .touch(
            window,
            crcbl_core::input::ContactId(contact),
            phase,
            crcbl_shell::PhysicalPoint {
                x: f64::from(at.x),
                y: f64::from(at.y),
            },
        )
        .expect("the headless shell reports TOUCH");
    engine.frame().expect("the fake never fails");
}

/// Posts one contact **and the emulated pointer the platform owes for it**,
/// then runs a frame.
///
/// The obligation on any backend that sets `ShellCaps::TOUCH`: every contact
/// on the touch stream, and the primary one *also* as a pointer. A test that
/// scripted only the contacts would be modelling a platform that does not
/// exist, and would never see the double-fire this file guards against.
pub(super) fn primary_finger(
    engine: &mut Loop<crcbl_shell::HeadlessShell, FakeGame>,
    contact: u32,
    phase: crcbl_core::input::TouchPhase,
    at: glam::Vec2,
) {
    use crcbl_core::input::TouchPhase;
    let window = engine.window();
    let point = crcbl_shell::PhysicalPoint {
        x: f64::from(at.x),
        y: f64::from(at.y),
    };
    let shell = engine.shell_mut();
    shell
        .touch(window, crcbl_core::input::ContactId(contact), phase, point)
        .expect("the headless shell reports TOUCH");
    match phase {
        TouchPhase::Began | TouchPhase::Ended | TouchPhase::Cancelled => {
            let state = if matches!(phase, TouchPhase::Began) {
                crcbl_shell::ButtonState::Pressed
            } else {
                crcbl_shell::ButtonState::Released
            };
            shell
                .button(
                    window,
                    crcbl_core::input::PointerButton::Left,
                    state,
                    Some(point),
                )
                .expect("the window is live");
        }
        TouchPhase::Moved => shell
            .move_pointer(window, point, (0.0, 0.0))
            .expect("the window is live"),
    }
    engine.frame().expect("the fake never fails");
}

/// The centre of the button the menu on screen is showing, in framebuffer
/// pixels.
pub(super) fn menu_button(engine: &Loop<crcbl_shell::HeadlessShell, FakeGame>) -> glam::Vec2 {
    let layout = engine.menu_layout().expect("a menu is on screen");
    let item = layout.items()[0];
    (item.min + item.max) * 0.5
}

/// A loop whose swapchain has settled and whose start menu is up.
pub(super) fn with_a_menu() -> Loop<crcbl_shell::HeadlessShell, FakeGame> {
    let mut engine = hosted(None);
    // The fixture's swapchain settles at its final extent a frame or two
    // in, and a menu laid out before that is laid out for a surface about
    // to change size.
    for _ in 0..3 {
        engine.frame().expect("the fake never fails");
    }
    assert_eq!(engine.menu_kind(), FakeMenu::Start, "no menu to press");
    engine
}

/// Pauses through the key, which is the loop's own route to the panel.
pub(super) fn pause_key(engine: &mut Loop<crcbl_shell::HeadlessShell, FakeGame>) {
    let window = engine.window();
    for state in [
        crcbl_shell::ButtonState::Pressed,
        crcbl_shell::ButtonState::Released,
    ] {
        engine
            .shell_mut()
            .key(window, PAUSE_KEY, state)
            .expect("the window is live");
    }
    engine.frame().expect("the fake never fails");
}

/// [`tap`]s `key` and runs the frame that reads it.
pub(super) fn tap_and_frame(engine: &mut Hosted, key: crcbl_core::input::KeyCode) {
    tap(engine, key);
    engine.frame().expect("the fake never fails");
}

/// A served fixture with no menu on screen and its first frames run.
pub(super) fn playing() -> Loop<crcbl_shell::HeadlessShell, FakeGame> {
    let mut engine = with_a_menu();
    tap_and_frame(&mut engine, MENU_ACTIVATE_KEY);
    engine.frame().expect("the fake never fails");
    assert!(engine.game().served, "PLAY did not serve");
    assert_eq!(engine.menu_kind(), FakeMenu::None);
    engine
}

/// Which row of the menu on screen is selected.
pub(super) fn selected_row(engine: &Loop<crcbl_shell::HeadlessShell, FakeGame>) -> usize {
    engine
        .menus()
        .current()
        .expect("a menu is on screen")
        .selected()
}

// ---- the debug console -------------------------------------------------

/// A loop hosting [`FakeGame`], typed at through its headless shell.
pub(super) type Hosted = Loop<crcbl_shell::HeadlessShell, FakeGame>;

/// Presses `key` and releases it, the way a finger does.
pub(super) fn tap(engine: &mut Hosted, key: crcbl_core::input::KeyCode) {
    let window = engine.window;
    engine
        .shell_mut()
        .key_press(window, key)
        .expect("the window is live");
    engine
        .shell_mut()
        .key_release(window, key)
        .expect("the window is live");
}

/// Commits `text`, the way a keyboard layout does.
///
/// The only way a character reaches a field: `TextCommit` carries the
/// layout's answer, and a field rebuilt from key codes could not type in a
/// language whose letters are not on them.
pub(super) fn typed(engine: &mut Hosted, text: &str) {
    let window = engine.window;
    engine
        .shell_mut()
        .commit_text(window, text)
        .expect("the window is live");
}

/// One frame of a loop with no budget to spend.
pub(super) fn step(engine: &mut Hosted) {
    assert_eq!(
        engine.frame_body().expect("the fake never fails"),
        Flow::Continue
    );
}

/// A loop whose console the console key has just opened, and whose field
/// the frame after that engaged.
///
/// **Two frames, and the second one is load-bearing.** The panel is an
/// element tree: the frame the key arrives on toggles the console after the
/// console's own frame has already run, so the first build is the next one,
/// and a tree engages a widget for the build that comes after the one that
/// asked. Nothing is lost in the meantime — `ConsolePanel` queues the edits
/// it cannot apply yet — but a check that wants to read the field on its
/// very next frame wants the field already taking keys.
pub(super) fn with_console_open() -> Hosted {
    let mut engine = hosted(None);
    assert!(!engine.console().is_open(), "a run starts with it closed");
    tap(&mut engine, CONSOLE_KEY);
    step(&mut engine);
    assert!(
        engine.console().is_open(),
        "the console key opens the panel"
    );
    step(&mut engine);
    assert!(
        engine.console().panel().is_editing(),
        "the panel's field did not engage on the frame after it was built"
    );
    engine
}

/// Types `line` into the open console and submits it.
pub(super) fn run_line(engine: &mut Hosted, line: &str) {
    typed(engine, line);
    tap(engine, crcbl_core::input::KeyCode::Enter);
    step(engine);
}

/// Every line the console printed during `logs`, in order.
pub(super) fn console_lines(logs: &crcbl_core::log::Capture) -> Vec<String> {
    logs.records()
        .iter()
        .filter(|record| record.target == crcbl_core::log::CONSOLE_TARGET)
        .map(|record| record.message.clone())
        .collect()
}

// ---- the console a finger reaches ---------------------------------------

/// A finger that lands at `at` and lifts, as a real backend reports it.
///
/// [`primary_finger`] and not a bare contact, because the platform owes the
/// emulated pointer as well: on the web the same `pointerdown` that carries
/// the contact also drives `__crcbl_web_pointer_button`, and a test that
/// scripted only the contact would be modelling a platform that does not
/// exist. It is also what makes the "and the game never saw the press"
/// halves below mean anything.
pub(super) fn glass(engine: &mut Hosted, at: glam::Vec2) {
    use crcbl_core::input::TouchPhase;
    primary_finger(engine, 1, TouchPhase::Began, at);
    primary_finger(engine, 1, TouchPhase::Ended, at);
}

/// Gets the fixture's start menu out of the way and lets the surface settle.
///
/// Both are preconditions for reading a press: `FakeGame` shows `PLAY`
/// until it is served and the loop keeps every press away from a game with
/// a panel up, and the fixture's framebuffer is resized to its window over
/// the first frames — so a control aimed at the size it was built with is
/// aimed at a corner that has since moved.
pub(super) fn serve(engine: &mut Hosted) {
    tap(engine, SERVE_KEY);
    for _ in 0..3 {
        step(engine);
    }
    assert!(
        engine.menu_layout().is_none(),
        "the fixture would not leave its start menu",
    );
}

/// A mouse click at `at`, with no contact anywhere — a desktop's press.
pub(super) fn click(engine: &mut Hosted, at: glam::Vec2) {
    let window = engine.window;
    let position = Some(crcbl_shell::PhysicalPoint {
        x: f64::from(at.x),
        y: f64::from(at.y),
    });
    for state in [
        crcbl_shell::ButtonState::Pressed,
        crcbl_shell::ButtonState::Released,
    ] {
        engine
            .shell_mut()
            .button(
                window,
                crcbl_core::input::PointerButton::Left,
                state,
                position,
            )
            .expect("the window is live");
        step(engine);
    }
}

/// Where the console panel put `cap` on the last frame, in framebuffer
/// pixels.
///
/// Read off the layout the console's own frame built rather than laid out
/// again here: the panel is an element tree and a second build in the same
/// frame would take the field's edits a second time.
pub(super) fn key_at(engine: &Hosted, cap: crcbl_ui::console::KeyCap) -> glam::Vec2 {
    let layout = engine
        .console()
        .layout()
        .expect("the console has been through a frame");
    let key = layout
        .keyboard()
        .keys()
        .iter()
        .find(|key| key.cap == cap)
        .unwrap_or_else(|| panic!("the on-screen keyboard has no {cap:?} key"));
    (key.min + key.max) * 0.5
}

/// How many presses the game has been handed.
pub(super) fn presses(engine: &Hosted) -> usize {
    engine
        .game
        .pointers
        .iter()
        .filter(|pointer| pointer.pressed)
        .count()
}

/// The stack a fixture hands over, over storage that reaches no disk.
pub(super) fn a_stack() -> crate::settings::SharedSettings {
    crate::settings::SharedSettings::new(SettingsStack::from_storage(
        &crcbl_store::MemoryStorage::new(),
    ))
}
