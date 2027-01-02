//! The adapter walk and the device: choosing an adapter that can present to
//! the window and building the presenter once the device arrives.

use super::*;

/// Why [`Presenter::start_device`] started no device.
///
/// A [`PresentError`] with one refusal told apart: the backend's
/// `create_surface` answering [`HalError::Unsupported`], which says this
/// backend cannot present to the window at all (Vulkan and a transparent
/// Win32 window). An unpinned open answers that one by trying the next
/// backend, through [`PendingInstance::fall_through`]; everything else ends
/// the open.
#[derive(Debug)]
pub(super) enum StartRefusal {
    /// `create_surface` refused the target as unsupported.
    Surface(HalError),
    /// Anything else.
    Failed(PresentError),
}

impl core::fmt::Display for StartRefusal {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Surface(error) => write!(f, "{error}"),
            Self::Failed(error) => write!(f, "{error}"),
        }
    }
}

impl From<StartRefusal> for PresentError {
    fn from(refusal: StartRefusal) -> Self {
        match refusal {
            StartRefusal::Surface(error) => Self::Hal(error),
            StartRefusal::Failed(error) => error,
        }
    }
}

impl From<PresentError> for StartRefusal {
    fn from(error: PresentError) -> Self {
        Self::Failed(error)
    }
}

impl From<HalError> for StartRefusal {
    fn from(error: HalError) -> Self {
        Self::Failed(error.into())
    }
}

impl From<PinMiss> for StartRefusal {
    fn from(error: PinMiss) -> Self {
        Self::Failed(error.into())
    }
}

impl Presenter {
    /// Creates the surface, picks an adapter and starts the device request.
    ///
    /// `open` is the request being started, for the same reason
    /// [`finish`](Self::finish) takes it.
    pub(super) fn start_device(
        instance: Box<dyn Instance>,
        open: &PendingPresenter,
    ) -> Result<OpenStage, StartRefusal> {
        let instance: Arc<dyn Instance> = Arc::from(instance);
        let adapters = instance.adapters();
        let mut choice = pick_adapter(&adapters, open)?;

        // Every return from here on destroys it, by dropping it.
        let owned = OpenSurface::new(
            Arc::clone(&instance),
            create_surface(instance.as_ref(), open)?,
        );
        let surface = owned.surface();

        let display = rank_for_surface(instance.as_ref(), open, &adapters, surface, &mut choice);
        let candidates = choice.candidates();
        let mut probe = probe_adapters(instance.as_ref(), open, surface, candidates);

        // Only once every adapter was asked: one that composites the window as
        // it was made always wins over drawing it opaque.
        apply_opaque_fallback(instance.as_ref(), open, &mut probe);

        let pin = open.adapter_pin.as_deref();
        let pick = open.adapter_pick.as_ref().map(OwnedPick::borrow);
        let Some((adapter, caps, composite_alpha, device_caps)) = probe.chosen else {
            return Err(refusal(
                &choice,
                pin,
                pick,
                probe.last_error,
                probe.alpha_refused,
            ));
        };
        let why = match (&choice, pin, pick) {
            (Choice::Pinned(_), Some(pin), _) => {
                format!("pinned by {ADAPTER_ENV_VAR}={}", pin.trim())
            }
            (Choice::Picked(_), _, Some(pick)) => format!("picked by the program, {pick:?}"),
            _ => format!(
                "the first of {} enumerated that can present, ranked for {:?} with the display \
                 on adapter {}, {ADAPTER_ENV_VAR} unset",
                adapters.len(),
                open.power_preference,
                display.map_or_else(|| "unknown".to_owned(), |id| id.0.to_string()),
            ),
        };
        log::info!(
            "hal: {} adapter {:?} ({:?}), {why}, geometry {:?}, binding {:?}, lighting {:?}",
            instance.backend(),
            adapter.name,
            adapter.device_type,
            device_caps.geometry_path(),
            device_caps.binding_model(),
            device_caps.lighting_path()
        );

        if let Some(reported) = caps.current_extent
            && reported != open.extent
        {
            log::info!(
                "hal: surface reports {reported:?} but the shell configured {:?}; \
                 using the shell's size",
                open.extent
            );
        }
        open_device(open, owned, adapter.id, &caps, composite_alpha)
    }

    /// Builds the presenter once the device has arrived.
    ///
    /// `open` is the request being finished — everything decided before the
    /// device arrived and still needed after it: the extent, the pacing and
    /// the ring depth. Carried as the object rather than unpacked into more
    /// parameters, because the next thing start-up learns early and uses late
    /// would be one more.
    pub(super) fn finish(
        mut surface: OpenSurface,
        adapter: crcbl_hal::AdapterId,
        config: SwapchainConfig,
        device: Arc<dyn Device>,
        open: &PendingPresenter,
    ) -> Result<Self, PresentError> {
        let (extent, pacing, frames_in_flight) = (open.extent, open.pacing, open.frames_in_flight);
        let queue = device
            .queue(QueueKind::Graphics)
            .ok_or(PresentError::Unusable("no graphics queue"))?;
        // `is_gpu` rather than a capability: what is asked is whether a present
        // reaches the window at all, which no real backend fails and the
        // recorder never does — not a difference between backends that draw.
        let answers_requests =
            device.backend().is_gpu() || matches!(open.target, crcbl_hal::SurfaceTarget::Offscreen);

        // Asked before anything is made, so nothing after the timeline can
        // fail and leave it behind.
        let opened_on = surface
            .instance()
            .adapters()
            .into_iter()
            .find(|info| info.id == adapter)
            .ok_or(PresentError::Unusable(
                "the opened adapter is not the instance's",
            ))?;
        let opened_backend = GpuBackend::of_kind(surface.instance().backend());

        let swapchain = device.create_swapchain(&config.desc(surface.surface()))?;
        surface.hold_swapchain(Arc::clone(&device), swapchain);
        let (format, present_mode, image_count, alpha) = (
            config.format,
            config.present_mode,
            config.image_count,
            config.composite_alpha,
        );
        log::info!(
            "hal: swapchain {}x{} {format:?} {present_mode:?} {alpha:?} alpha ({image_count} images)",
            extent.0,
            extent.1
        );

        let timeline = if device
            .caps()
            .features
            .contains(Features::TIMELINE_SEMAPHORE)
        {
            Some(device.create_semaphore(&SemaphoreDesc {
                label: Some("crcbl frames in flight"),
                kind: SemaphoreKind::Timeline { initial_value: 0 },
            })?)
        } else {
            log::debug!("hal: no timeline semaphores; retiring command buffers with wait_idle");
            None
        };

        // Which of the two pacing stories this run gets, said once at start-up
        // rather than branched on per frame: `acquire` calls the wait either
        // way, and a device without the capability answers it immediately.
        if device.caps().features.contains(Features::PRESENT_FEEDBACK) {
            log::info!("hal: pacing on presents, {frames_in_flight} frames deep");
        } else {
            log::debug!("hal: no present feedback; the frame limiter is the only pacing");
        }

        let mut gpu_choice = GpuChoice::of(opened_backend, &opened_on);
        let gpu_choice_overridden = crate::gpu_choice::overridden(
            open.adapter_pin.is_some(),
            open.adapter_pick.is_some(),
            opened_backend,
        );
        let mut gpu_choice_outcome = open.outcome.clone();
        if let Some(driver) = &open.display_driver {
            gpu_choice = gpu_choice.with_vulkan_driver(driver.clone());
        }
        if let Some(saved) = &open.choice {
            if saved.names(&opened_on) {
                if let Some(driver) = saved.vulkan_driver().filter(|_| open.scoped) {
                    gpu_choice = gpu_choice.with_vulkan_driver(driver.to_owned());
                }
            } else {
                gpu_choice_outcome =
                    ChoiceOutcome::Stale("its adapter cannot present this window".to_owned());
            }
        }

        let (instance, surface) = surface.hand_over();
        Ok(Self {
            instance,
            device,
            queue,
            surface,
            adapter,
            swapchain,
            config,
            timeline,
            submitted: 0,
            pacing,
            // Nothing has been presented, so nothing has been observed, and
            // `Unknown` is exactly what "the display has not said" resolves
            // through — which for `Auto` is the vsync the swapchain was just
            // created on. The first present may move it; see `settle_pacing`.
            effective_pacing: pacing.resolve(DisplayTiming::Unknown),
            frames_in_flight,
            in_flight: VecDeque::with_capacity(frames_in_flight + 1),
            configured_extent: extent,
            // Not asked yet, and the query is only meaningful after a present —
            // see `settle_pacing`.
            observed_timing: None,
            window: open.window,
            answers_requests,
            present_hook: open.present_hook.clone().filter(|_| answers_requests),
            frame: FrameGate::Open,
            gpu_choice,
            gpu_choice_outcome,
            gpu_choice_overridden,
            waits: Vec::with_capacity(1),
            signals: Vec::with_capacity(2),
            batch: Vec::with_capacity(1),
        })
    }
}

/// What probing this open's candidates found.
#[derive(Debug)]
struct Probe<'a> {
    /// The adapter that passed every check, with the surface's caps, its alpha
    /// and the adapter's own caps.
    chosen: Option<(
        crcbl_hal::AdapterInfo,
        crcbl_hal::SurfaceCaps,
        CompositeAlpha,
        crcbl_hal::DeviceCaps,
    )>,
    /// The error of the last adapter the surface could not be asked about.
    last_error: Option<HalError>,
    /// Whether some adapter offered a surface and lacked only the premultiplied
    /// alpha the window needs.
    alpha_refused: bool,
    /// The first adapter that lacked only the premultiplied alpha, kept for the
    /// opaque fallback.
    opaque_fallback: Option<(&'a crcbl_hal::AdapterInfo, crcbl_hal::SurfaceCaps)>,
}

/// Picks the adapters to walk from the pin, the program's pick and the power
/// preference.
fn pick_adapter<'a>(
    adapters: &'a [crcbl_hal::AdapterInfo],
    open: &PendingPresenter,
) -> Result<Choice<'a>, StartRefusal> {
    if adapters.is_empty() {
        return Err(PresentError::Unusable("no adapter").into());
    }
    // Resolved before the surface exists, so a pin that names nothing here
    // leaves nothing to tear down.
    let pin = open.adapter_pin.as_deref();
    let pick = open.adapter_pick.as_ref().map(OwnedPick::borrow);
    let choice = crate::adapter::choose(adapters, pin, pick, open.power_preference, None)?;
    Ok(choice)
}

/// Creates the surface for `open`'s target, telling an unsupported target
/// apart from any other failure.
fn create_surface(
    instance: &dyn Instance,
    open: &PendingPresenter,
) -> Result<SurfaceHandle, StartRefusal> {
    // SAFETY: `target` was produced by the caller's shell for a window that
    // must still be live — `request_open` documents that obligation — so
    // every handle in it names an object of the stated kind. The caller
    // keeps the shell, and therefore the window, alive until after
    // `destroy`, which tears the swapchain and surface down first. This is
    // the whole `Instance::create_surface` contract.
    match unsafe { instance.create_surface(&open.target) } {
        Ok(surface) => Ok(surface),
        Err(error @ HalError::Unsupported { .. }) => Err(StartRefusal::Surface(error)),
        Err(error) => Err(error.into()),
    }
}

/// Ranks the adapters again now that the window's surface exists, and moves
/// the program's saved choice to the front. Returns the display adapter the
/// ranking was told about.
fn rank_for_surface<'a>(
    instance: &dyn Instance,
    open: &PendingPresenter,
    adapters: &'a [crcbl_hal::AdapterInfo],
    surface: SurfaceHandle,
    choice: &mut Choice<'a>,
) -> Option<crcbl_hal::AdapterId> {
    // Ranked again now that there is a surface to ask about: which adapter
    // drives the window's display can overrule the preference. A backend
    // that cannot tell, or a query that fails, leaves the preference alone.
    let display = match instance.display_adapter(surface) {
        Ok(display) => display,
        Err(error) => {
            log::debug!("hal: cannot tell which adapter drives this window's display: {error}");
            None
        }
    };
    if let Choice::Ranked(ranked) = choice {
        *ranked = crate::adapter::rank(adapters, open.power_preference, display);
        // The saved choice ahead of the ranking: it is what this program
        // ran on, and the walk still goes on past it if it cannot present.
        if let Some(saved) = &open.choice
            && let Some(at) = ranked.iter().position(|adapter| saved.names(adapter))
        {
            let adapter = ranked.remove(at);
            ranked.insert(0, adapter);
        }
    }
    display
}

/// Probes every candidate against `surface` for the first adapter that can
/// present the window.
fn probe_adapters<'a>(
    instance: &dyn Instance,
    open: &PendingPresenter,
    surface: SurfaceHandle,
    candidates: &[&'a crcbl_hal::AdapterInfo],
) -> Probe<'a> {
    // **Adapter selection is surface-aware, and has to be.** Running on real
    // hardware found a discrete radv GPU that enumerates first and *cannot
    // present to an Xvfb window* — while the software rasteriser behind it can.
    // An `Err` here means "not this one", not "give up". A pin narrows the walk
    // to one adapter, so there it does mean "give up".
    //
    // A transparent window narrows it again: an adapter whose surface
    // offers no premultiplied alpha cannot present it as it was made, so
    // the walk goes on to the next one, and only when none can is the
    // open refused (see `composite_alpha_for`).
    //
    // **The adapter's caps are asked last, of the one adapter that passed
    // everything else**, because on D3D12 asking creates a driver device —
    // the start-up cost lazy description exists to avoid paying for every
    // adapter. One the driver will not open is "not this one" too.
    let transparent = open.target.transparent();
    let mut probe = Probe {
        chosen: None,
        last_error: None,
        alpha_refused: false,
        opaque_fallback: None,
    };
    for &adapter in candidates {
        match instance.surface_caps(surface, adapter.id) {
            Ok(caps) if caps.preferred_format().is_some() => {
                let Some(alpha) = composite_alpha_for(transparent, &caps.composite_alpha) else {
                    log::debug!(
                        "hal: adapter {:?} offers no premultiplied alpha for this transparent \
                         window (only {:?}); trying the next",
                        adapter.name,
                        caps.composite_alpha
                    );
                    probe.alpha_refused = true;
                    if probe.opaque_fallback.is_none() {
                        probe.opaque_fallback = Some((adapter, caps));
                    }
                    continue;
                };
                let device_caps = match instance.adapter_caps(adapter.id) {
                    Ok(device_caps) => device_caps,
                    Err(error) => {
                        log::debug!(
                            "hal: adapter {:?} will not open ({error}); trying the next",
                            adapter.name
                        );
                        probe.last_error = Some(error);
                        continue;
                    }
                };
                probe.chosen = Some((adapter.clone(), caps, alpha, device_caps));
                break;
            }
            Ok(_) => log::debug!(
                "hal: adapter {:?} offers no usable surface format; trying the next",
                adapter.name
            ),
            Err(error) => {
                log::debug!(
                    "hal: adapter {:?} cannot serve this surface ({error}); trying the next",
                    adapter.name
                );
                probe.last_error = Some(error);
            }
        }
    }
    probe
}

/// Falls back to presenting the window opaque on the first adapter that lacked
/// only the premultiplied alpha, when `open` prefers an opaque window over none.
fn apply_opaque_fallback(instance: &dyn Instance, open: &PendingPresenter, probe: &mut Probe<'_>) {
    if probe.chosen.is_some() || open.transparency != Transparency::Preferred {
        return;
    }
    let Some((adapter, caps)) = probe.opaque_fallback.take() else {
        return;
    };
    match instance.adapter_caps(adapter.id) {
        Ok(device_caps) => {
            log::warn!(
                "hal: no adapter offers premultiplied alpha for this transparent \
                 window; presenting it opaque on {:?}, as Transparency::Preferred \
                 allows",
                adapter.name
            );
            probe.chosen = Some((adapter.clone(), caps, CompositeAlpha::Opaque, device_caps));
        }
        Err(error) => probe.last_error = Some(error),
    }
}

/// Builds the refusal for an open whose probe chose no adapter.
fn refusal(
    choice: &Choice<'_>,
    pin: Option<&str>,
    pick: Option<AdapterPick<'_>>,
    last_error: Option<HalError>,
    alpha_refused: bool,
) -> StartRefusal {
    let named = match (choice, pin, pick) {
        (Choice::Pinned(named), Some(pin), _) => Some((
            *named,
            format!("{ADAPTER_ENV_VAR}={}", pin.trim()),
            format!("unset {ADAPTER_ENV_VAR} to walk every adapter"),
        )),
        (Choice::Picked(named), _, Some(pick)) => Some((
            *named,
            format!("the program's pick {pick:?}"),
            "pick none to walk every adapter".to_owned(),
        )),
        _ => None,
    };
    StartRefusal::Failed(match (named, last_error) {
        (Some((named, who, remedy)), error) => {
            let reason = match error {
                Some(error) => error.to_string(),
                None if alpha_refused => NO_PREMULTIPLIED_ALPHA.to_owned(),
                None => "it offers no usable surface format".to_owned(),
            };
            PresentError::AdapterPin(PinMiss::new(format!(
                "{who} chose adapter {id} {name:?} type={kind:?}, and it cannot present \
                 to this window: {reason}. No other adapter is tried, because that \
                 would be a run on a device nobody named; {remedy}.",
                id = named.id.0,
                name = named.name,
                kind = named.device_type,
            )))
        }
        // Before an adapter that could not see the surface at all: one
        // that could, and lacked only the alpha, is the closer miss.
        _ if alpha_refused => PresentError::Unusable(NO_PREMULTIPLIED_ALPHA),
        (_, Some(error)) => error.into(),
        (_, None) => PresentError::Unusable("no adapter can present to this window"),
    })
}

/// Builds the swapchain's config and starts the device request for the adapter
/// the probe chose.
fn open_device(
    open: &PendingPresenter,
    surface: OpenSurface,
    adapter: crcbl_hal::AdapterId,
    caps: &crcbl_hal::SurfaceCaps,
    composite_alpha: CompositeAlpha,
) -> Result<OpenStage, StartRefusal> {
    let config = swapchain_config(caps, open.extent, open.pacing, composite_alpha)?;

    // The one call that may take more than an instant. On the web it is a
    // promise; here it is a `PendingDevice` the caller polls.
    let pending = surface.instance().request_device(&DeviceDesc {
        label: Some(open.label.as_str()),
        adapter,
        required_features: open.required_features,
        // Asked for on every open, whatever the caller asked: retiring
        // frames in flight is the presenter's own job, and a device grants
        // only what was requested, so unasked it reports none and every
        // frame falls back to `wait_idle`.
        optional_features: open.optional_features | Features::TIMELINE_SEMAPHORE,
        compatible_surface: Some(surface.surface()),
    })?;

    Ok(OpenStage::Device {
        adapter,
        config,
        pending,
        surface,
    })
}
