//! Shared fixtures for the presenter tests: a headless shell, a null
//! device and its recorder, and the helpers the other modules build on.

use super::*;

/// A headless shell and one window on it.
pub(super) fn shell() -> (HeadlessShell, WindowId) {
    let mut shell = HeadlessShell::new();
    let window = shell
        .create_window(&crcbl_shell::WindowDesc::default())
        .expect("headless always creates a window");
    (shell, window)
}

/// A request for `target` with no stage started yet, for a test that runs
/// [`Presenter::start_device`] itself.
pub(super) fn request(
    target: crcbl_hal::SurfaceTarget,
    extent: (u32, u32),
    label: &str,
    pacing: Pacing,
    optional_features: Features,
    adapter_pin: Option<&str>,
) -> PendingPresenter {
    PendingPresenter::new(
        OpenStage::Done,
        target,
        extent,
        &PresenterDesc {
            label,
            adapter_pin,
            optional_features,
            pacing,
            ..PresenterDesc::default()
        },
    )
    .expect("the default ring is at least one frame deep")
}

/// Polls `pending` until it yields the presenter.
pub(super) fn finish_open(mut pending: PendingPresenter) -> Presenter {
    loop {
        if let Some(presenter) = pending.poll().expect("the null backend cannot fail here") {
            return presenter;
        }
    }
}

/// Opens a presenter on a null instance the caller picked, which the registry
/// cannot do: [`crate::backend`]'s null entry is always the `gpu_driven`
/// preset, and a downgrade needs a device that grants less than that.
///
/// The shell comes back with the presenter because it owns the window the
/// surface was made for, and `create_surface`'s contract has that window
/// outliving the surface.
pub(super) fn open_null_context(
    instance: crcbl_hal::null::NullInstance,
    optional_features: Features,
    pacing: Pacing,
) -> (HeadlessShell, Presenter) {
    let (shell, window) = shell();
    let pending = Presenter::request_open_on(
        Box::new(instance),
        &shell,
        window,
        (320, 240),
        &PresenterDesc {
            label: "downgrade test",
            optional_features,
            pacing,
            ..PresenterDesc::default()
        },
    )
    .expect("the null backend opens everywhere");
    let gpu = finish_open(pending);
    (shell, gpu)
}

/// A start-up request for a headless window, with `adapter_pin` standing
/// in for [`crate::adapter::pin`] so no test touches the process
/// environment.
///
/// The shell comes back with it because the request's surface target names
/// that shell's window.
pub(super) fn adapter_walk_request(adapter_pin: Option<&str>) -> (HeadlessShell, PendingPresenter) {
    let (shell, window) = shell();
    let target = shell
        .surface_target(window)
        .expect("the headless window is still alive");
    let pending = request(
        target,
        (320, 240),
        "adapter walk test",
        Pacing::Off,
        Features::empty(),
        adapter_pin,
    );
    (shell, pending)
}

/// A Wayland target for a window that was or was not made transparent.
///
/// The null backend's `create_surface` reads nothing but the variant's
/// name, so the dangling handles are never dereferenced; a headless
/// window's target is `Offscreen`, which carries no transparency at all.
pub(super) fn wayland_target(transparent: bool) -> crcbl_hal::SurfaceTarget {
    crcbl_hal::SurfaceTarget::Wayland {
        display: core::ptr::NonNull::dangling(),
        surface: core::ptr::NonNull::dangling(),
        transparent,
        main_device: None,
    }
}

/// A real [`Presenter`] on the null backend, and the recorder that decides
/// when its device misbehaves.
///
/// By hand rather than through the registry because the point is to *hold*
/// the recorder. The window is handed back with it because it outlives the
/// presenter and still has to be destroyed.
pub(super) fn null_context(
    label: &str,
    pacing: Pacing,
) -> (
    HeadlessShell,
    WindowId,
    crcbl_hal::null::Recorder,
    Presenter,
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
    HeadlessShell,
    WindowId,
    crcbl_hal::null::Recorder,
    Presenter,
) {
    use crcbl_hal::null::Recorder;

    let (mut shell, window) = shell();
    let mut shell_events = 0;
    let extent =
        wait_for_configure(&mut shell, window, &mut |_| shell_events += 1).expect("configured");

    let recorder = Recorder::new();
    let pending = Presenter::request_open_on(
        Box::new(instance.with_recorder(recorder.clone())),
        &shell,
        window,
        extent,
        &PresenterDesc {
            label,
            optional_features: optional,
            pacing,
            ..PresenterDesc::default()
        },
    )
    .expect("the null backend opens everywhere");
    let gpu = finish_open(pending);
    (shell, window, recorder, gpu)
}

/// One frame on a null presenter, shaped like every caller's `draw`: acquire,
/// an empty command buffer, submit and present — with `Ok(None)` from
/// `acquire` reported as [`FrameOutcome::Reconfigured`], which is what every
/// sample does with it.
pub(super) fn null_frame(gpu: &mut Presenter) -> Result<FrameOutcome, PresentError> {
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

/// The presents and the rebuilds the recorder saw, in the order it saw
/// them.
///
/// What [`presents`] and [`reconfigures`] cannot answer: whether the rebuild
/// happened *after* the frame reached the display or instead of it. Both
/// orders leave the same two counts behind.
pub(super) fn presentation_sequence(recorder: &crcbl_hal::null::Recorder) -> Vec<&'static str> {
    recorder
        .events()
        .iter()
        .filter_map(|event| match event {
            crcbl_hal::null::Event::Presented { .. } => Some("present"),
            crcbl_hal::null::Event::Reconfigured { .. } => Some("reconfigure"),
            _ => None,
        })
        .collect()
}

/// The whole of a paced frame as the recorder saw it: the pacing wait — with
/// one that lapsed named apart from one that was answered — then the
/// acquire, the present and any rebuild.
///
/// [`presentation_sequence`] cannot be used for a timed-out wait, because
/// the acquire is exactly what the candidate policies disagree about and it
/// does not appear there: a presenter that skipped the frame and one that
/// rendered it both leave a present-and-rebuild stream that is empty of
/// rebuilds.
pub(super) fn paced_frame_sequence(recorder: &crcbl_hal::null::Recorder) -> Vec<&'static str> {
    recorder
        .events()
        .iter()
        .filter_map(|event| match event {
            crcbl_hal::null::Event::PresentWaited {
                timed_out: true, ..
            } => Some("wait timed out"),
            crcbl_hal::null::Event::PresentWaited { .. } => Some("wait"),
            crcbl_hal::null::Event::Acquired { .. } => Some("acquire"),
            crcbl_hal::null::Event::Presented { .. } => Some("present"),
            crcbl_hal::null::Event::Reconfigured { .. } => Some("reconfigure"),
            _ => None,
        })
        .collect()
}
