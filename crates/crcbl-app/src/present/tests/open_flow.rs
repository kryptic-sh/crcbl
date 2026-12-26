//! Opening a presenter: the polled open, the adapter walk and the lines
//! the walk writes for the adapter it takes or refuses.

use super::*;

/// **A ring of no frames is refused when the open starts**, rather than
/// underflowing the retirement depth on the first submit.
#[test]
fn a_ring_of_no_frames_is_refused() {
    let (shell, window) = shell();
    let refused = Presenter::request_open_on(
        Box::new(crcbl_hal::null::NullInstance::gpu_driven()),
        &shell,
        window,
        (320, 240),
        &PresenterDesc {
            frames_in_flight: 0,
            ..PresenterDesc::default()
        },
    )
    .expect_err("a presenter cannot keep no frames in flight");
    assert!(
        matches!(
            refused,
            PresentError::Unusable("a presenter needs at least one frame in flight")
        ),
        "{refused}"
    );
}

// ---- opening -----------------------------------------------------------------

/// The browser's start-up shape, driven on a headless shell with the null
/// backend: `request_open` never blocks, and polling it produces exactly
/// the presenter `open` would have produced.
///
/// `open` itself is this loop with a `yield_now` in it, so a break in the
/// state machine breaks both — which is the point of having only one.
#[test]
fn a_presenter_can_be_opened_by_polling_instead_of_blocking() {
    let (shell, window) = shell();
    let mut pending = Presenter::request_open(
        &shell,
        window,
        (320, 240),
        &PresenterDesc {
            label: "polled open",
            backend: Some(GpuBackend::Null),
            ..PresenterDesc::default()
        },
    )
    .expect("the null backend is always registered");

    let mut polls = 0;
    let mut gpu = loop {
        polls += 1;
        assert!(polls < 64, "the null backend must not poll forever");
        if let Some(presenter) = pending.poll().expect("nothing here can fail") {
            break presenter;
        }
    };
    assert_eq!(gpu.extent(), (320, 240));
    assert_eq!(gpu.frames_in_flight(), FRAMES_IN_FLIGHT);
    assert_eq!(
        gpu.device().backend(),
        crcbl_hal::BackendKind::Null,
        "the backend asked for by value is the one that opened"
    );

    // Polling a spent request is a caller bug, not a second presenter.
    let error = pending.poll().expect_err("the presenter was already taken");
    assert!(matches!(error, PresentError::Unusable(_)), "{error}");

    gpu.drain().expect("nothing was submitted");
    gpu.destroy()
        .expect("teardown is in the seam's stated order");
}

/// The start of the capabilities plan's (`docs/backends.md`) downgrade line,
/// exactly as [`PendingPresenter::poll`] writes it.
const DOWNGRADE_LINE: &str = "hal: this device does not have";

/// **A presenter retires frames on a timeline without being asked to.** A
/// device grants only requested features, so a caller that left
/// `TIMELINE_SEMAPHORE` out of its optional features used to get no timeline
/// and a `wait_idle` per frame, on a device that had one.
#[test]
fn a_presenter_asks_for_the_timeline_it_retires_frames_on() {
    use crcbl_hal::null::NullInstance;

    let asked = PresenterDesc::default().optional_features;
    assert!(!asked.contains(Features::TIMELINE_SEMAPHORE));
    let (_shell, gpu) = open_null_context(NullInstance::gpu_driven(), asked, Pacing::Off);
    assert!(
        gpu.device
            .caps()
            .features
            .contains(Features::TIMELINE_SEMAPHORE),
        "the device was opened without the timeline"
    );
    assert!(gpu.timeline.is_some(), "frames retire with wait_idle");
}

/// **The downgrade line is an assertion target, not decoration.**
///
/// The capabilities plan makes it the engine's only evidence that a device
/// refused an optional feature. Nothing but this test reads it, so without it a
/// refactor could delete the `log::info!` in [`PendingPresenter::poll`] and
/// leave the suite green.
#[test]
fn a_device_that_grants_less_says_so() {
    use crcbl_hal::null::NullInstance;

    let logs = crcbl_core::log::capture();
    let (_shell, mut gpu) = open_null_context(
        // The WebGPU-shaped floor, asked for the GPU-driven bundle every game
        // asks for by default: it has neither bindless nor a GPU-side draw
        // count.
        NullInstance::portable(),
        PresenterDesc::default().optional_features | Features::GPU_DRIVEN,
        Pacing::Off,
    );

    let records = logs.records();
    let said: Vec<_> = records
        .iter()
        .filter(|record| record.message.starts_with(DOWNGRADE_LINE))
        .collect();
    assert_eq!(said.len(), 1, "once, at device creation: {records:?}");
    assert_eq!(said[0].level, log::Level::Info);
    assert!(
        said[0].message.contains("DESCRIPTOR_INDEXING -> binding"),
        "the line names the feature and the selector its absence moved: {}",
        said[0].message
    );

    gpu.drain().expect("nothing was submitted");
    gpu.destroy()
        .expect("teardown is in the seam's stated order");
}

/// The silence is the other half of the claim and the easier half to lose: a
/// line logged unconditionally reads as "downgraded to nothing" on every
/// device that granted the lot, which is most of them.
#[test]
fn a_device_that_grants_everything_says_nothing() {
    use crcbl_hal::null::NullInstance;

    let logs = crcbl_core::log::capture();
    let (_shell, mut gpu) = open_null_context(
        NullInstance::gpu_driven(),
        // Every flag here is in that preset's caps. The presenter's own default
        // set is deliberately not used: it asks for `PRESENT_FEEDBACK` and
        // `PRESENT_TIMING`, which this preset does not have, and their absence
        // is a real downgrade.
        Features::GPU_DRIVEN | Features::TIMESTAMP_QUERY | Features::DEBUG_MARKERS,
        Pacing::Off,
    );

    let records = logs.records();
    assert!(
        records
            .iter()
            .any(|record| record.message.contains("null adapter")),
        "the capture is live — this is the adapter line every open logs, and \
         without it the assertion below would pass on an empty buffer: {records:?}"
    );
    assert!(
        !records
            .iter()
            .any(|record| record.message.starts_with(DOWNGRADE_LINE)),
        "nothing was lost, so nothing is said: {records:?}"
    );

    gpu.drain().expect("nothing was submitted");
    gpu.destroy()
        .expect("teardown is in the seam's stated order");
}

// ---- the adapter walk --------------------------------------------------------

/// The debug line `start_device` writes for each adapter it passes over.
const REFUSED_LINE: &str = "hal: adapter ";

/// Runs [`Presenter::start_device`] against `instance` with `adapter_pin`
/// set, and hands back whatever it refused with.
///
/// The shell is dropped on the way out, which is only safe because nothing
/// survived the call: a failed start-up destroys the surface it made before
/// returning, so no object outlives the window it was made for.
fn start_device_error(
    instance: crcbl_hal::null::NullInstance,
    adapter_pin: Option<&str>,
) -> PresentError {
    let (_shell, pending) = adapter_walk_request(adapter_pin);
    match Presenter::start_device(Box::new(instance), &pending) {
        Ok(_) => panic!("nothing could serve this surface, so start-up must not have"),
        Err(error) => error.into(),
    }
}

/// **The adapter walk passes over one that cannot present and opens the
/// device on a later one.**
///
/// The case `crates/crcbl/tests/windowed_e2e.rs` says the loop exists for: a
/// discrete RADV GPU enumerates first under Xvfb and cannot present to the
/// window at all, while the software rasteriser behind it can. Until
/// [`Recorder::refuse_surface_on`](crcbl_hal::null::Recorder::refuse_surface_on)
/// and
/// [`NullInstance::with_adapters`](crcbl_hal::null::NullInstance::with_adapters)
/// existed, the null backend reported one adapter that never refused, so
/// `break`ing out of this loop on the first `Err` would have left the whole
/// suite green.
///
/// **The observable is `Presenter::adapter`** — the id `request_device` was
/// actually called with — not that start-up succeeded. A `break` on the
/// first refusal fails start-up outright, but a walk that took the *first*
/// adapter's caps and the *second* adapter's id, or the reverse, would
/// succeed here and be wrong on the machine this is modelling. The adapter
/// line the presenter logs is asserted beside it, because it is the only
/// record a run leaves of which adapter it took.
#[test]
fn the_adapter_walk_passes_over_one_that_cannot_present() {
    use crcbl_hal::AdapterId;
    use crcbl_hal::null::{NullInstance, Recorder};

    let logs = crcbl_core::log::capture();
    let recorder = Recorder::new();
    recorder.refuse_surface_on(AdapterId(0));
    let (_shell, mut gpu) = open_null_context(
        NullInstance::gpu_driven()
            .with_adapters(2)
            .with_recorder(recorder),
        Features::empty(),
        Pacing::Off,
    );
    assert_eq!(
        gpu.adapter,
        AdapterId(1),
        "the device was requested from the adapter that served the surface"
    );

    let records = logs.records();
    let chosen: Vec<_> = records
        .iter()
        .filter(|record| record.message.contains(", geometry "))
        .collect();
    assert_eq!(
        chosen.len(),
        1,
        "one adapter is taken, and named once: {records:?}"
    );
    assert!(
        chosen[0].message.contains("null adapter #1"),
        "the line names the adapter that served, not the one that refused: {}",
        chosen[0].message
    );
    let passed_over: Vec<_> = records
        .iter()
        .filter(|record| record.message.starts_with(REFUSED_LINE))
        .collect();
    assert_eq!(
        passed_over.len(),
        1,
        "the refusal is not silent — it is the only record of why the first \
         adapter was not used: {records:?}"
    );
    assert!(
        passed_over[0].message.contains("null adapter #0"),
        "{}",
        passed_over[0].message
    );

    gpu.drain().expect("nothing was submitted");
    gpu.destroy()
        .expect("teardown is in the seam's stated order");
}

/// **An exhausted walk and an empty adapter list fail differently**, and
/// each says which happened.
///
/// Two failures, two errors, and the distinction is the whole point:
/// "every adapter here refused this window" is a pairing problem a user can
/// act on — a second GPU, a display not wired to the card — while "no
/// adapter" is a machine with no GPU at all. An assertion that only checked
/// `is_err` would pass with the two collapsed into one message, and the
/// run's only diagnostic would then name the wrong cause half the time.
///
/// The refusal arm also carries the *adapter's own* error out rather than
/// replacing it with a sentence of the presenter's, which is what makes a
/// real backend's reason — `crcbl-vk`'s "no queue family on this adapter can
/// present to this surface" — reach the log at all.
#[test]
fn an_exhausted_adapter_walk_and_an_empty_one_fail_differently() {
    use crcbl_hal::null::{NullInstance, ObjectKind, Recorder};
    use crcbl_hal::{AdapterId, BackendKind};

    let logs = crcbl_core::log::capture();
    let recorder = Recorder::new();
    recorder.refuse_surface_on(AdapterId(0));
    recorder.refuse_surface_on(AdapterId(1));
    let exhausted = start_device_error(
        NullInstance::gpu_driven()
            .with_adapters(2)
            .with_recorder(recorder.clone()),
        None,
    );
    assert!(
        matches!(
            exhausted,
            PresentError::Hal(HalError::Unsupported {
                backend: BackendKind::Null,
                ..
            })
        ),
        "the adapter's own refusal is what comes out: {exhausted}"
    );
    assert_eq!(
        logs.records()
            .iter()
            .filter(|record| record.message.starts_with(REFUSED_LINE))
            .count(),
        2,
        "both adapters were asked; the walk ran out rather than stopping at the first"
    );
    assert_eq!(
        recorder.live_objects(ObjectKind::Surface),
        0,
        "the surface start-up made is destroyed on the way out, or every failed \
         open leaks one"
    );

    let empty = start_device_error(NullInstance::gpu_driven().with_adapters(0), None);
    assert!(
        matches!(empty, PresentError::Unusable("no adapter")),
        "a machine with no GPU is not a window nothing can present to: {empty}"
    );
    assert_ne!(
        exhausted.to_string(),
        empty.to_string(),
        "the two causes must be readable apart in a log, not only in a `match`"
    );
}

/// One enumerated adapter of class `device_type` at position `index`.
///
/// Built by hand because every null adapter is
/// [`DeviceType::Cpu`](crcbl_hal::DeviceType::Cpu) (see
/// [`NullInstance::with_adapters`](crcbl_hal::null::NullInstance::with_adapters)),
/// and a pin is only a choice on an enumeration with more than one class
/// in it.
fn fake_adapter(index: u32, device_type: crcbl_hal::DeviceType) -> crcbl_hal::AdapterInfo {
    crcbl_hal::AdapterInfo {
        id: crcbl_hal::AdapterId(index),
        name: format!("{device_type:?} #{index}"),
        vendor_id: 0x1002,
        device_id: 0x744c,
        device_type,
        driver: "test".to_owned(),
        backend: crcbl_hal::BackendKind::Null,
        luid: None,
    }
}

/// **A pin narrows the walk to the adapter it names; no pin walks every
/// adapter.**
///
/// The shape is the one `CRCBL_ADAPTER=cpu` met on the D3D12 desktop: the
/// GPU enumerates first and WARP is appended last, so a walk that ignored
/// the pin opened the GPU and said nothing about it. The unpinned half is
/// the other promise — every adapter, ranked rather than narrowed, because
/// that is what lets the surface-aware walk step past a GPU that cannot
/// present.
#[test]
fn a_pin_narrows_the_adapter_walk_to_the_class_it_names() {
    use crcbl_hal::{AdapterId, DeviceType};

    let adapters = [
        fake_adapter(0, DeviceType::Discrete),
        fake_adapter(1, DeviceType::Integrated),
        fake_adapter(2, DeviceType::Cpu),
    ];
    let ids = |pin| {
        crate::adapter::choose(&adapters, pin, None, PowerPreference::HighPerformance, None).map(
            |choice| {
                choice
                    .candidates()
                    .iter()
                    .map(|info| info.id)
                    .collect::<Vec<_>>()
            },
        )
    };

    assert_eq!(ids(Some("cpu")), Ok(vec![AdapterId(2)]));
    assert_eq!(ids(Some("integrated")), Ok(vec![AdapterId(1)]));
    assert_eq!(ids(Some("discrete")), Ok(vec![AdapterId(0)]));
    assert_eq!(
        ids(None),
        Ok(vec![AdapterId(0), AdapterId(1), AdapterId(2)]),
        "unpinned, the walk is every adapter, ranked for the preference"
    );
    let miss = ids(Some("virtual")).expect_err("there is no virtual adapter to name");
    assert!(miss.to_string().contains("no Virtual adapter"), "{miss}");
}

/// **A pinned open takes the adapter and says it was pinned; an unpinned
/// one says it walked.**
///
/// The adapter line is the only record a windowed run leaves of which
/// device drew it, and "which adapter" without "why that one" cannot tell a
/// pin that worked from a pin that was never read — the defect this line
/// exists to show.
#[test]
fn the_adapter_line_says_whether_the_adapter_was_pinned() {
    use crcbl_hal::null::NullInstance;

    for (pin, why) in [
        (Some("cpu"), "pinned by CRCBL_ADAPTER=cpu"),
        (None, "CRCBL_ADAPTER unset"),
    ] {
        let logs = crcbl_core::log::capture();
        let (_shell, mut pending) = adapter_walk_request(pin);
        pending.stage = Presenter::start_device(Box::new(NullInstance::gpu_driven()), &pending)
            .unwrap_or_else(|error| panic!("{pin:?}: the null adapter is a Cpu: {error}"));
        let mut gpu = finish_open(pending);

        let records = logs.records();
        let chosen: Vec<_> = records
            .iter()
            .filter(|record| record.message.contains(", geometry "))
            .collect();
        assert_eq!(chosen.len(), 1, "{pin:?}: {records:?}");
        assert!(
            chosen[0].message.contains(why),
            "{pin:?}: the line says why this adapter: {}",
            chosen[0].message
        );

        gpu.drain().expect("nothing was submitted");
        gpu.destroy()
            .expect("teardown is in the seam's stated order");
    }
}

/// **A pinned adapter that cannot present is refused, naming the pin,
/// rather than walked past.**
///
/// Unpinned, the same refusal is the adapter's own `HalError` and the walk
/// would have gone on to the next adapter (see
/// `the_adapter_walk_passes_over_one_that_cannot_present`). Pinned, going
/// on would open an adapter nobody named, so the error has to say which
/// pin chose the adapter that could not present — otherwise a run with
/// `CRCBL_ADAPTER` set reads as a broken window rather than a wrong pin.
#[test]
fn a_pinned_adapter_that_cannot_present_is_refused_naming_the_pin() {
    use crcbl_hal::AdapterId;
    use crcbl_hal::null::{NullInstance, ObjectKind, Recorder};

    let recorder = Recorder::new();
    recorder.refuse_surface_on(AdapterId(0));
    let unpinned = start_device_error(
        NullInstance::gpu_driven().with_recorder(recorder.clone()),
        None,
    );
    let refused = start_device_error(
        NullInstance::gpu_driven().with_recorder(recorder.clone()),
        Some("cpu"),
    );
    let PresentError::AdapterPin(why) = &refused else {
        panic!("the pin is what failed, not the backend: {refused}");
    };
    let why = why.to_string();
    assert!(why.contains("CRCBL_ADAPTER=cpu"), "{why}");
    assert!(why.contains("cannot present"), "{why}");
    // The adapter's own reason rides along: it is the only thing that says
    // *why* this adapter and this window do not pair.
    assert!(
        matches!(unpinned, PresentError::Hal(_)),
        "unpinned, the adapter's refusal is the error: {unpinned}"
    );
    assert!(why.contains(&unpinned.to_string()), "{why}\n{unpinned}");
    assert_eq!(
        recorder.live_objects(ObjectKind::Surface),
        0,
        "the surface is destroyed on the way out"
    );
}

/// **A pin that names no adapter here refuses before a surface exists.**
///
/// The null backend enumerates only [`crcbl_hal::DeviceType::Cpu`]
/// adapters, so `discrete` names nothing — the `CRCBL_ADAPTER=cpu` on a
/// runner with no WARP case, turned around. Refusing is
/// [`crate::adapter::select`]'s decision; this is that the presenter asks it.
#[test]
fn a_pin_that_names_no_adapter_here_refuses_the_open() {
    use crcbl_hal::null::NullInstance;

    let refused = start_device_error(NullInstance::gpu_driven(), Some("discrete"));
    let PresentError::AdapterPin(why) = &refused else {
        panic!("a pin that names nothing must not open anything: {refused}");
    };
    assert!(why.to_string().contains("no Discrete adapter"), "{refused}");
}

/// A [`crcbl_hal::null::NullInstance`] whose adapters report `classes`,
/// one each, in enumeration order.
///
/// The null backend calls every adapter a [`crcbl_hal::DeviceType::Cpu`],
/// and it is right to: it has one set of capabilities. A pin is only a
/// choice on an enumeration that mixes classes, so this relabels the
/// enumeration, answers `display` for the window's display adapter, records
/// each adapter whose caps are asked for in `probes`, refuses `unopenable`'s
/// as a driver that will not open it, and forwards everything else
/// untouched.
#[derive(Debug)]
struct ClassedInstance {
    inner: crcbl_hal::null::NullInstance,
    classes: Vec<crcbl_hal::DeviceType>,
    display: Option<crcbl_hal::AdapterId>,
    probes: std::sync::Arc<std::sync::Mutex<Vec<crcbl_hal::AdapterId>>>,
    unopenable: Option<crcbl_hal::AdapterId>,
}

impl ClassedInstance {
    /// `inner`, relabelled with `classes`, with nothing else injected.
    fn new(inner: crcbl_hal::null::NullInstance, classes: Vec<crcbl_hal::DeviceType>) -> Self {
        Self {
            inner,
            classes,
            display: None,
            probes: std::sync::Arc::default(),
            unopenable: None,
        }
    }
}

impl Instance for ClassedInstance {
    fn backend(&self) -> crcbl_hal::BackendKind {
        self.inner.backend()
    }

    fn adapters(&self) -> Vec<crcbl_hal::AdapterInfo> {
        self.inner
            .adapters()
            .into_iter()
            .zip(&self.classes)
            .map(|(info, &device_type)| crcbl_hal::AdapterInfo {
                device_type,
                ..info
            })
            .collect()
    }

    unsafe fn create_surface(
        &self,
        target: &crcbl_hal::SurfaceTarget,
    ) -> Result<SurfaceHandle, HalError> {
        // SAFETY: forwarded unchanged, so the caller's obligation for
        // `target` is the inner instance's.
        unsafe { self.inner.create_surface(target) }
    }

    fn destroy_surface(&self, surface: SurfaceHandle) {
        self.inner.destroy_surface(surface);
    }

    fn surface_caps(
        &self,
        surface: SurfaceHandle,
        adapter: crcbl_hal::AdapterId,
    ) -> Result<crcbl_hal::SurfaceCaps, HalError> {
        self.inner.surface_caps(surface, adapter)
    }

    fn display_adapter(
        &self,
        surface: SurfaceHandle,
    ) -> Result<Option<crcbl_hal::AdapterId>, HalError> {
        // The inner instance still checks the handle.
        self.inner.display_adapter(surface)?;
        Ok(self.display)
    }

    fn adapter_caps(
        &self,
        adapter: crcbl_hal::AdapterId,
    ) -> Result<crcbl_hal::DeviceCaps, HalError> {
        self.probes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(adapter);
        if self.unopenable == Some(adapter) {
            return Err(HalError::Backend("this driver will not open it".to_owned()));
        }
        self.inner.adapter_caps(adapter)
    }

    fn request_device(
        &self,
        desc: &DeviceDesc<'_>,
    ) -> Result<Box<dyn crcbl_hal::PendingDevice>, HalError> {
        self.inner.request_device(desc)
    }
}

/// **The presenter opens on the adapter the pin names, and on the first one
/// without a pin.**
///
/// The enumeration is D3D12's on this desktop: a GPU first, the software
/// rasteriser after it. Before the engine asked [`crate::adapter::select`],
/// `CRCBL_ADAPTER=cpu` opened the GPU here and the harness printed the
/// mismatch. The adapter is read back from the finished presenter rather
/// than from the walk, because the device is what the pin is about.
#[test]
fn the_context_opens_on_the_adapter_the_pin_names() {
    use crcbl_hal::null::NullInstance;
    use crcbl_hal::{AdapterId, DeviceType};

    for (pin, want) in [
        (Some("cpu"), (AdapterId(1), DeviceType::Cpu)),
        (None, (AdapterId(0), DeviceType::Discrete)),
    ] {
        let (_shell, mut pending) = adapter_walk_request(pin);
        let instance = ClassedInstance::new(
            NullInstance::gpu_driven().with_adapters(2),
            vec![DeviceType::Discrete, DeviceType::Cpu],
        );
        pending.stage = Presenter::start_device(Box::new(instance), &pending)
            .unwrap_or_else(|error| panic!("{pin:?}: both adapters can present: {error}"));
        let mut gpu = finish_open(pending);

        let opened = gpu
            .adapter()
            .expect("the presenter's own adapter is enumerable");
        assert_eq!(
            (opened.id, opened.device_type),
            want,
            "{pin:?}: the presenter opened {:?}",
            opened.name
        );

        gpu.drain().expect("nothing was submitted");
        gpu.destroy()
            .expect("teardown is in the seam's stated order");
    }
}

/// Starts a presenter on a desktop's enumeration — a discrete GPU, then an
/// integrated one — with `desc`'s adapter fields, and hands back the adapter
/// it opened on or what it refused with.
fn open_on_desktop(
    desc: &PresenterDesc<'_>,
    refuse: Option<crcbl_hal::AdapterId>,
) -> Result<crcbl_hal::AdapterId, PresentError> {
    open_on(desc, refuse, None)
}

/// [`open_on_desktop`], with the backend saying `display` drives the
/// window's display.
fn open_on(
    desc: &PresenterDesc<'_>,
    refuse: Option<crcbl_hal::AdapterId>,
    display: Option<crcbl_hal::AdapterId>,
) -> Result<crcbl_hal::AdapterId, PresentError> {
    use crcbl_hal::DeviceType;
    use crcbl_hal::null::{NullInstance, Recorder};

    let (shell, window) = shell();
    let target = shell
        .surface_target(window)
        .expect("the headless window is still alive");
    let mut pending = PendingPresenter::new(OpenStage::Done, target, (320, 240), desc)
        .expect("the default ring is at least one frame deep");
    let recorder = Recorder::new();
    if let Some(adapter) = refuse {
        recorder.refuse_surface_on(adapter);
    }
    let instance = ClassedInstance {
        display,
        ..ClassedInstance::new(
            NullInstance::gpu_driven()
                .with_adapters(2)
                .with_recorder(recorder),
            vec![DeviceType::Discrete, DeviceType::Integrated],
        )
    };
    pending.stage = Presenter::start_device(Box::new(instance), &pending)?;
    let mut gpu = finish_open(pending);
    let opened = gpu.adapter().expect("the presenter's own adapter").id;
    gpu.drain().expect("nothing was submitted");
    gpu.destroy()
        .expect("teardown is in the seam's stated order");
    Ok(opened)
}

/// **The power preference reaches the walk**: an app's presenter opens the
/// integrated GPU by default, and one asking for `HighPerformance` the
/// discrete one, on the same enumeration with no display to say otherwise.
#[test]
fn the_presenter_ranks_adapters_by_its_power_preference() {
    use crcbl_hal::AdapterId;

    assert_eq!(
        open_on_desktop(&PresenterDesc::default(), None).ok(),
        Some(AdapterId(1)),
        "a presenter defaults to LowPower"
    );
    let fast = PresenterDesc {
        power_preference: PowerPreference::HighPerformance,
        ..PresenterDesc::default()
    };
    assert_eq!(open_on_desktop(&fast, None).ok(), Some(AdapterId(0)));
    // Ranked, so an adapter that cannot present is still stepped past.
    assert_eq!(
        open_on_desktop(&fast, Some(AdapterId(0))).ok(),
        Some(AdapterId(1))
    );
}

/// **The display's adapter reaches the walk**: a window on a display the
/// discrete GPU drives opens it even though the presenter asks for
/// `LowPower`, and one the integrated GPU drives stays on it.
#[test]
fn the_presenter_asks_which_adapter_drives_the_display() {
    use crcbl_hal::AdapterId;

    let app = PresenterDesc::default();
    assert_eq!(
        open_on(&app, None, Some(AdapterId(0))).ok(),
        Some(AdapterId(0))
    );
    assert_eq!(
        open_on(&app, None, Some(AdapterId(1))).ok(),
        Some(AdapterId(1))
    );
}

/// **Adapters are probed in rank order, and the walk stops at the first
/// that serves**: listing them probes none, an adapter the driver will not
/// open is stepped past, and the adapters ranked after the one that opened
/// are never probed. On D3D12 each probe is a driver device, so a walk that
/// probed every adapter would be the start-up cost this exists to avoid.
#[test]
fn adapters_are_probed_in_rank_order_and_only_until_one_serves() {
    use crcbl_hal::null::NullInstance;
    use crcbl_hal::{AdapterId, DeviceType};

    let (shell, window) = shell();
    let target = shell
        .surface_target(window)
        .expect("the headless window is still alive");
    let mut pending = PendingPresenter::new(
        OpenStage::Done,
        target,
        (320, 240),
        &PresenterDesc::default(),
    )
    .expect("the default ring is at least one frame deep");
    let instance = ClassedInstance {
        unopenable: Some(AdapterId(1)),
        ..ClassedInstance::new(
            NullInstance::gpu_driven().with_adapters(3),
            vec![
                DeviceType::Discrete,
                DeviceType::Integrated,
                DeviceType::Cpu,
            ],
        )
    };
    let probes = std::sync::Arc::clone(&instance.probes);
    instance.adapters();
    assert!(
        probes.lock().expect("not poisoned").is_empty(),
        "listing adapters probes none"
    );

    pending.stage = Presenter::start_device(Box::new(instance), &pending)
        .unwrap_or_else(|error| panic!("the discrete adapter opens: {error}"));
    let mut gpu = finish_open(pending);
    assert_eq!(gpu.adapter().map(|info| info.id), Some(AdapterId(0)));
    // LowPower ranks the integrated adapter first; it will not open, so the
    // discrete one is next, and the software one is never asked.
    assert_eq!(
        *probes.lock().expect("not poisoned"),
        [AdapterId(1), AdapterId(0)]
    );
    gpu.drain().expect("nothing was submitted");
    gpu.destroy()
        .expect("teardown is in the seam's stated order");
}

/// **A program's pick opens the adapter it names and nothing else**: a
/// picked adapter that cannot present is refused naming the pick, not walked
/// past, and the variable's pin still wins over a pick.
#[test]
fn a_program_pick_opens_its_adapter_or_refuses() {
    use crcbl_hal::{AdapterId, DeviceType};

    let pick = PresenterDesc {
        adapter_pick: Some(AdapterPick::Class(DeviceType::Discrete)),
        ..PresenterDesc::default()
    };
    assert_eq!(open_on_desktop(&pick, None).ok(), Some(AdapterId(0)));

    let refused = open_on_desktop(&pick, Some(AdapterId(0))).expect_err("only the pick is tried");
    let PresentError::AdapterPin(why) = &refused else {
        panic!("the pick is what failed, not the backend: {refused}");
    };
    let why = why.to_string();
    assert!(why.contains("the program's pick"), "{why}");
    assert!(why.contains("cannot present"), "{why}");

    let pinned = PresenterDesc {
        adapter_pin: Some("integrated"),
        ..pick
    };
    assert_eq!(open_on_desktop(&pinned, None).ok(), Some(AdapterId(1)));
}
