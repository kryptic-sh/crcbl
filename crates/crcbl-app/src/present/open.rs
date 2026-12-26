//! Opening a presenter: the blocking entry points, the polled state machine
//! and an open on a shared device.

use super::*;

impl SharedGpu {
    /// A presenter for `window` on this handle's instance and device; see
    /// [`Presenter`'s docs](Presenter#one-device-for-several-windows).
    ///
    /// Only the window's own half of `desc` is read: the label, the pacing,
    /// [`PresenterDesc::frames_in_flight`] and
    /// [`PresenterDesc::transparency`]. The backend, the adapter and its
    /// choice, and the optional features are the shared device's already; a
    /// [`PresenterDesc::required_features`] the shared device lacks is refused
    /// rather than ignored. Blocking needs no polling here, because the device
    /// already exists.
    ///
    /// The window must stay alive until the returned presenter is destroyed,
    /// as [`Presenter::request_open`] requires.
    ///
    /// # Errors
    ///
    /// [`PresentError`] if the window went away, if
    /// [`PresenterDesc::frames_in_flight`] is zero, if the shared device lacks a
    /// required feature, if the shared adapter cannot present to the window —
    /// one on a display driven by another GPU, say, which wants a presenter of
    /// its own from [`Presenter::request_open`] — or if a HAL call fails.
    pub fn open<S: Shell + ?Sized>(
        &self,
        shell: &S,
        window: WindowId,
        extent: (u32, u32),
        desc: &PresenterDesc<'_>,
    ) -> Result<Presenter, PresentError> {
        let granted = self.device.caps().features;
        if !granted.contains(desc.required_features) {
            return Err(PresentError::Unusable(
                "the shared device lacks a feature this window requires",
            ));
        }
        let target = Presenter::target(shell, window)?;
        let mut open = PendingPresenter::new(OpenStage::Done, target, extent, desc)?;
        open.window = Some(window);
        open.present_hook = Presenter::present_hook(shell, window)?;

        // SAFETY: as in `start_device` — `target` came from the caller's shell
        // for a window that must outlive the presenter, which is this
        // function's documented obligation, and `destroy` tears the swapchain
        // and surface down before the caller may destroy the window.
        let surface = unsafe { self.instance.create_surface(&open.target) }?;
        let caps = match self.instance.surface_caps(surface, self.adapter) {
            Ok(caps) if caps.preferred_format().is_some() => caps,
            Ok(_) | Err(_) => {
                self.instance.destroy_surface(surface);
                return Err(PresentError::Unusable(
                    "the shared adapter cannot present to that window",
                ));
            }
        };
        let composite_alpha = match composite_alpha_for(
            open.target.transparent(),
            &caps.composite_alpha,
        ) {
            Some(alpha) => alpha,
            None if open.transparency == Transparency::Preferred => {
                log::warn!(
                    "hal: the shared adapter offers no premultiplied alpha for this transparent \
                     window; presenting it opaque, as Transparency::Preferred allows"
                );
                CompositeAlpha::Opaque
            }
            None => {
                self.instance.destroy_surface(surface);
                return Err(PresentError::Unusable(NO_PREMULTIPLIED_ALPHA));
            }
        };
        let config = match swapchain_config(&caps, extent, open.pacing, composite_alpha) {
            Ok(config) => config,
            Err(error) => {
                self.instance.destroy_surface(surface);
                return Err(error);
            }
        };
        log::info!("hal: {:?} opened on a shared device", open.label);
        Presenter::finish(
            Arc::clone(&self.instance),
            surface,
            self.adapter,
            config,
            Arc::clone(&self.device),
            &open,
        )
    }
}

impl PendingPresenter {
    /// A request for `target` whose instance is `stage`'s, with everything
    /// else from `desc`.
    pub(super) fn new(
        stage: OpenStage,
        target: crcbl_hal::SurfaceTarget,
        extent: (u32, u32),
        desc: &PresenterDesc<'_>,
    ) -> Result<Self, PresentError> {
        if desc.frames_in_flight == 0 {
            return Err(PresentError::Unusable(
                "a presenter needs at least one frame in flight",
            ));
        }
        Ok(Self {
            stage,
            target,
            window: None,
            present_hook: None,
            extent,
            label: desc.label.to_string(),
            required_features: desc.required_features,
            optional_features: desc.optional_features,
            pacing: desc.pacing,
            frames_in_flight: desc.frames_in_flight,
            adapter_pin: desc.adapter_pin.map(str::to_owned),
            adapter_pick: desc.adapter_pick.map(OwnedPick::new),
            power_preference: desc.power_preference,
            transparency: desc.transparency,
            backend: desc.backend,
            choice: None,
            scoped: false,
            outcome: ChoiceOutcome::NotGiven,
            display_driver: None,
        })
    }

    /// Drops the saved choice as no longer holding, for `why`, and opens again
    /// on every driver when the instance was on its driver alone.
    fn choice_stale(&mut self, why: String) -> Result<(), PresentError> {
        log::info!("hal: the saved GPU choice no longer holds ({why}); opening without it");
        self.outcome = ChoiceOutcome::Stale(why);
        self.choice = None;
        if core::mem::take(&mut self.scoped) {
            self.stage = OpenStage::Instance(request_backend(self.backend)?);
        }
        Ok(())
    }

    /// Advances the open. `Ok(None)` means "not yet, poll again next frame".
    ///
    /// # Errors
    ///
    /// [`PresentError`] if no backend opened, if the backend exposes no
    /// adapter, no graphics queue or no surface format, if the adapter pin
    /// names an adapter that is not here or cannot present (see
    /// [`Presenter::request_open`]), or if any HAL call failed. Polling after the
    /// presenter was handed over is a caller bug and reports
    /// [`PresentError::Unusable`].
    pub fn poll(&mut self) -> Result<Option<Presenter>, PresentError> {
        loop {
            match core::mem::replace(&mut self.stage, OpenStage::Done) {
                OpenStage::Instance(mut pending) => {
                    let Some(instance) = pending.poll()? else {
                        self.stage = OpenStage::Instance(pending);
                        return Ok(None);
                    };
                    // The stage is left `Done` if this fails, which is what
                    // makes a failed open stay failed rather than retrying a
                    // half-built presenter on the next frame.
                    let backend = instance.backend();
                    // An instance on every driver, checked against the saved
                    // choice: one on its driver alone was checked as it opened.
                    let on = GpuBackend::of_kind(backend);
                    let (other_backend, absent) =
                        self.choice.as_ref().map_or((false, false), |choice| {
                            let other = on != choice.backend();
                            let named = instance
                                .adapters()
                                .iter()
                                .any(|adapter| choice.names(adapter));
                            (other, !other && !named)
                        });
                    if other_backend {
                        self.outcome = ChoiceOutcome::Ignored(Ignored::OtherBackend(on));
                        self.choice = None;
                    } else if absent {
                        self.choice_stale(format!("no {on} adapter here is the one it names"))?;
                    }
                    let scoped = self.scoped;
                    let display_driver = self.display_driver.is_some();
                    match Presenter::start_device(instance, self) {
                        Err(refusal) if scoped => {
                            let error: PresentError = refusal.into();
                            self.choice_stale(error.to_string())?;
                        }
                        Err(refusal) if display_driver => {
                            let error: PresentError = refusal.into();
                            log::info!(
                                "hal: the display's driver alone cannot open this window \
                                 ({error}); opening on every driver"
                            );
                            self.display_driver = None;
                            self.stage = OpenStage::Instance(request_backend(self.backend)?);
                        }
                        Ok(stage) => self.stage = stage,
                        Err(StartRefusal::Surface(error)) if pending.fall_through(&error) => {
                            // Never silent: which backend a window ended up
                            // on, and why not the first, is the question a
                            // bug report starts with.
                            log::info!(
                                "hal: the {backend} backend cannot present to this {} window \
                                 ({error}); trying the next backend",
                                self.target.platform_name()
                            );
                            self.stage = OpenStage::Instance(pending);
                        }
                        Err(refusal) => return Err(refusal.into()),
                    }
                }
                OpenStage::Device {
                    instance,
                    surface,
                    adapter,
                    config,
                    mut pending,
                } => match pending.poll()? {
                    crcbl_hal::DeviceRequestState::Pending => {
                        self.stage = OpenStage::Device {
                            instance,
                            surface,
                            adapter,
                            config,
                            pending,
                        };
                        return Ok(None);
                    }
                    crcbl_hal::DeviceRequestState::Ready(device) => {
                        // The capabilities plan's (`docs/backends.md`) one
                        // downgrade line, said here rather than at adapter
                        // selection because this is the first point that knows
                        // what the device actually *granted* — an adapter's
                        // report is only what it could have given. Nothing is
                        // logged when it granted the lot, and that silence is
                        // the useful half: it tells a reader that
                        // `IndirectPerBatch` was the device's ceiling rather
                        // than something the descriptor never asked for.
                        let absent = crcbl_hal::downgrades(self.optional_features, &device.caps());
                        if !absent.is_empty() {
                            log::info!("hal: this device does not have {absent}");
                        }
                        return Presenter::finish(
                            Arc::from(instance),
                            surface,
                            adapter,
                            config,
                            Arc::from(device),
                            self,
                        )
                        .map(Some);
                    }
                },
                OpenStage::Done => {
                    return Err(PresentError::Unusable(
                        "this GPU context was already opened",
                    ));
                }
            }
        }
    }
}

/// The backend instance `backend` names, or the table's choice, not yet open.
fn request_backend(backend: Option<GpuBackend>) -> Result<PendingInstance, PresentError> {
    Ok(match backend {
        Some(backend) => crate::backend::request_open_backend(backend)?,
        None => crate::backend::request_open()?,
    })
}

/// Where an open with `desc` starts: on the saved choice's Vulkan driver
/// alone where it has one and that driver still shows its adapter, on its
/// D3D12 adapter alone where that is still here, else as `desc` asks. Sets
/// `open`'s choice, its outcome so far and whether the instance holds the
/// choice alone; see [`crate::gpu_choice`].
fn start_open(desc: &PresenterDesc<'_>, open: &mut PendingPresenter) -> Result<(), PresentError> {
    let Some(choice) = desc.gpu_choice else {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some((instance, manifest)) = display_driver(desc, &open.target) {
            open.display_driver = Some(manifest);
            open.stage = OpenStage::Instance(crate::backend::opened(
                GpuBackend::Vulkan,
                Box::new(instance),
            ));
            return Ok(());
        }
        open.stage = OpenStage::Instance(request_backend(desc.backend)?);
        return Ok(());
    };
    let backend = choice.backend();
    let pinned = desc.adapter_pin.is_some();
    let picked = desc.adapter_pick.is_some();
    open.outcome = if let Some(why) = crate::gpu_choice::overridden(pinned, picked, backend) {
        ChoiceOutcome::Ignored(Ignored::Overridden(why))
    } else if desc.backend.is_some_and(|wanted| wanted != backend) {
        ChoiceOutcome::Ignored(Ignored::OtherBackend(backend))
    } else if matches!(backend, GpuBackend::Vulkan | GpuBackend::Dx12) {
        open.choice = Some(choice.clone());
        ChoiceOutcome::Used
    } else {
        ChoiceOutcome::Ignored(Ignored::Unsupported(backend))
    };
    #[cfg(target_os = "windows")]
    if let Some(choice) = open
        .choice
        .as_ref()
        .filter(|choice| choice.backend() == GpuBackend::Dx12)
    {
        match crcbl_dx12::Dx12Instance::open_adapter(choice.luid(), |adapter| choice.names(adapter))
        {
            Ok(instance) => {
                log::info!("hal: opening on the saved GPU choice's D3D12 adapter alone");
                open.scoped = true;
                open.stage = OpenStage::Instance(crate::backend::opened(
                    GpuBackend::Dx12,
                    Box::new(instance),
                ));
                return Ok(());
            }
            Err(why) => open.choice_stale(why)?,
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(manifest) = open.choice.as_ref().and_then(GpuChoice::vulkan_driver) {
        let opened = crcbl_vk::drivers::Driver::read(manifest)
            .map_err(|error| error.to_string())
            .and_then(|driver| {
                crcbl_vk::VkInstance::open_driver(&driver).map_err(|error| error.to_string())
            });
        match opened {
            Ok(instance) => {
                log::info!(
                    "hal: opening on the saved GPU choice's driver alone, {}",
                    manifest.display()
                );
                open.scoped = true;
                open.stage = OpenStage::Instance(crate::backend::opened(
                    GpuBackend::Vulkan,
                    Box::new(instance),
                ));
                return Ok(());
            }
            Err(why) => open.choice_stale(why)?,
        }
    }
    open.stage = OpenStage::Instance(request_backend(desc.backend)?);
    Ok(())
}

/// An instance on the Vulkan driver of the GPU driving `target`'s display,
/// opened alone, and its manifest — for an open with no saved choice, so even
/// a program's first start loads one driver rather than every one.
///
/// Taken only where it changes nothing but what is loaded: the open would be
/// on Vulkan, nothing names an adapter (no pin, pick or loader driver
/// variable), and [`adapter::rank`](crate::adapter::rank) would put the
/// display's adapter first anyway — it is discrete, or it is integrated and
/// the program prefers low power. A game preferring high performance on a
/// laptop whose iGPU drives the panel wants the discrete GPU, so it opens on
/// every driver. The display is the window system's DRM device (Wayland's
/// dmabuf `main_device`, X11's DRI3 device) and its vendor sysfs's, so this
/// is Linux's; elsewhere it answers `None` and the open goes on as before.
/// Only drivers that could serve that vendor are opened
/// ([`crcbl_vk::drivers::for_vendor`]), so on a laptop with an Intel panel
/// NVIDIA's driver is never loaded.
#[cfg(not(target_arch = "wasm32"))]
fn display_driver(
    desc: &PresenterDesc<'_>,
    target: &crcbl_hal::SurfaceTarget,
) -> Option<(crcbl_vk::VkInstance, std::path::PathBuf)> {
    use crcbl_hal::DeviceType;

    let named = desc.adapter_pin.is_some()
        || desc.adapter_pick.is_some()
        || crate::gpu_choice::overridden(false, false, GpuBackend::Vulkan).is_some();
    if named || crate::backend::first_tried(desc.backend) != Some(GpuBackend::Vulkan) {
        return None;
    }
    let device = match target {
        crcbl_hal::SurfaceTarget::Wayland { main_device, .. }
        | crcbl_hal::SurfaceTarget::Xcb { main_device, .. } => (*main_device)?,
        _ => return None,
    };
    let vendor = crcbl_vk::drivers::drm_vendor(device)?;
    for driver in crcbl_vk::drivers::for_vendor(vendor) {
        let Ok(instance) = crcbl_vk::VkInstance::open_driver(&driver) else {
            continue;
        };
        let Some(adapter) = instance.drm_adapter(device) else {
            continue;
        };
        let ranks_first = match adapter.device_type {
            DeviceType::Discrete => true,
            DeviceType::Integrated => desc.power_preference == PowerPreference::LowPower,
            _ => false,
        };
        if !ranks_first {
            log::debug!(
                "hal: the display's adapter {:?} does not rank first for {:?}; \
                 opening on every driver",
                adapter.name,
                desc.power_preference
            );
            return None;
        }
        log::info!(
            "hal: opening on the display's driver alone, {} ({:?})",
            driver.manifest.display(),
            adapter.name
        );
        return Some((instance, driver.manifest));
    }
    None
}

impl Presenter {
    /// Creates an instance, a surface for `window`, a device and a swapchain.
    ///
    /// `extent` must come from the window system — call this only after the
    /// first configure ([`crate::window::wait_for_configure`]), because a
    /// swapchain needs a size and an unconfigured window does not have one.
    ///
    /// Blocks until the device arrives, so it does not exist on `wasm32`: in a
    /// browser the promise behind that device is resolved by the event loop
    /// this call would be *inside*. Browser code calls
    /// [`request_open`](Self::request_open) and polls.
    ///
    /// [`request_open`](Self::request_open) says which adapter is taken.
    ///
    /// # Errors
    ///
    /// [`PresentError`] if no backend opened, if the backend exposes no
    /// adapter, no graphics queue or no surface format, if the adapter pin
    /// names an adapter that is not here or cannot present, or if any HAL call
    /// fails.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn open<S: Shell + ?Sized>(
        shell: &S,
        window: WindowId,
        extent: (u32, u32),
        desc: &PresenterDesc<'_>,
    ) -> Result<Self, PresentError> {
        Self::request_open(shell, window, extent, desc)?.block()
    }

    /// The same presenter with no window behind it, at `extent`.
    ///
    /// [`SurfaceTarget::Offscreen`](crcbl_hal::SurfaceTarget) is a target every
    /// backend implements and none of them dereferences, so this needs no shell,
    /// no display server and no `unsafe` from the caller. Frames are acquired,
    /// submitted and "presented" exactly as they are on a window; a present to
    /// an offscreen ring simply returns the image to the ring.
    ///
    /// Blocking, like [`open`](Self::open), and absent on `wasm32` for the same
    /// reason.
    ///
    /// # Errors
    ///
    /// [`PresentError`] on everything [`open`](Self::open) reports it for,
    /// minus the window.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn open_offscreen(
        extent: (u32, u32),
        desc: &PresenterDesc<'_>,
    ) -> Result<Self, PresentError> {
        Self::request_open_offscreen(extent, desc)?.block()
    }

    /// Starts opening the instance, surface, device and swapchain, without
    /// blocking.
    ///
    /// The non-blocking form of `open`, and the only one a browser
    /// can use: both halves of start-up that a browser defers — adapter
    /// enumeration and `requestDevice` — are promises there. Poll the returned
    /// [`PendingPresenter`] once per frame until it yields.
    ///
    /// The window must stay alive from this call until the presenter is
    /// destroyed; the surface is created part-way through, once an instance
    /// exists.
    ///
    /// # Which adapter
    ///
    /// [`crate::adapter::choose`] decides. With neither
    /// [`PresenterDesc::adapter_pin`] nor [`PresenterDesc::adapter_pick`] set,
    /// every adapter is walked in [`crate::adapter::rank`]'s order for
    /// [`PresenterDesc::power_preference`] and the first that can present to
    /// the window is taken — a GPU that cannot present is stepped past. With
    /// either set, only the adapter it names is tried, and one that cannot
    /// present fails the open with [`PresentError::AdapterPin`] rather than
    /// falling back to an adapter nobody named. The start-up log line says
    /// which adapter was taken and what chose it.
    ///
    /// # Errors
    ///
    /// [`PresentError`] if the registry has no such backend, if
    /// [`PresenterDesc::frames_in_flight`] is zero, or if the window went away
    /// before its surface could be described. Everything else is reported from
    /// [`PendingPresenter::poll`].
    pub fn request_open<S: Shell + ?Sized>(
        shell: &S,
        window: WindowId,
        extent: (u32, u32),
        desc: &PresenterDesc<'_>,
    ) -> Result<PendingPresenter, PresentError> {
        // A value from a registry rather than a type, which is the whole
        // difference between "the caller knows about Vulkan" and "the caller
        // knows there are backends".
        let target = Self::target(shell, window)?;
        let mut pending = PendingPresenter::new(OpenStage::Done, target, extent, desc)?;
        pending.window = Some(window);
        pending.present_hook = Self::present_hook(shell, window)?;
        start_open(desc, &mut pending)?;
        Ok(pending)
    }

    /// [`request_open`](Self::request_open) with no window behind it, as
    /// `open_offscreen` opens.
    ///
    /// # Errors
    ///
    /// [`PresentError`] if the registry has no such backend or
    /// [`PresenterDesc::frames_in_flight`] is zero.
    pub fn request_open_offscreen(
        extent: (u32, u32),
        desc: &PresenterDesc<'_>,
    ) -> Result<PendingPresenter, PresentError> {
        let mut pending = PendingPresenter::new(
            OpenStage::Done,
            crcbl_hal::SurfaceTarget::Offscreen,
            extent,
            desc,
        )?;
        start_open(desc, &mut pending)?;
        Ok(pending)
    }

    /// [`request_open`](Self::request_open) on an instance the caller already
    /// opened, rather than one from [`crate::backend`]'s table.
    ///
    /// For a caller that has to hold the instance itself: a test holding the
    /// null backend's recorder, or a tool that enumerated the adapters before
    /// deciding. [`PresenterDesc::backend`] is not read — the instance already
    /// is one — and nothing falls through to another backend if this one
    /// cannot present to the window.
    ///
    /// The surface is created and the adapter chosen here, so a window this
    /// instance cannot serve is refused by this call rather than by a poll.
    ///
    /// # Errors
    ///
    /// [`PresentError`] if the window went away, if
    /// [`PresenterDesc::frames_in_flight`] is zero, or on anything
    /// [`PendingPresenter::poll`] reports while choosing the adapter and
    /// starting the device.
    pub fn request_open_on<S: Shell + ?Sized>(
        instance: Box<dyn Instance>,
        shell: &S,
        window: WindowId,
        extent: (u32, u32),
        desc: &PresenterDesc<'_>,
    ) -> Result<PendingPresenter, PresentError> {
        let target = Self::target(shell, window)?;
        let mut pending = PendingPresenter::new(OpenStage::Done, target, extent, desc)?;
        pending.window = Some(window);
        pending.present_hook = Self::present_hook(shell, window)?;
        pending.stage = Self::start_device(instance, &pending)?;
        Ok(pending)
    }

    /// The surface target `shell` describes `window` with.
    ///
    /// The join: `shell` produced this, and only a HAL backend looks inside
    /// it. Taken when the open starts rather than at poll time so the shell is
    /// not borrowed for the whole of start-up.
    fn target<S: Shell + ?Sized>(
        shell: &S,
        window: WindowId,
    ) -> Result<crcbl_hal::SurfaceTarget, PresentError> {
        let target = shell.surface_target(window).map_err(|_| {
            PresentError::Unusable("the window went away before its surface was made")
        })?;
        log::debug!(
            "hal: creating a surface for a {} target",
            target.platform_name()
        );
        Ok(target)
    }

    /// The hook `shell` has for presents to `window`, if any.
    fn present_hook<S: Shell + ?Sized>(
        shell: &S,
        window: WindowId,
    ) -> Result<Option<PresentHook>, PresentError> {
        shell.present_hook(window).map_err(|_| {
            PresentError::Unusable("the window went away before its presenter was opened")
        })
    }
}

impl PendingPresenter {
    /// Polls until the presenter arrives. The blocking half of
    /// [`Presenter::open`].
    #[cfg(not(target_arch = "wasm32"))]
    fn block(mut self) -> Result<Presenter, PresentError> {
        loop {
            if let Some(presenter) = self.poll()? {
                return Ok(presenter);
            }
            std::thread::yield_now();
        }
    }
}
