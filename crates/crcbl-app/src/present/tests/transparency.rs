//! Composite alpha for transparent windows: what a surface offers, the
//! fallback only where asked and the swapchain built with it.

use super::*;

// ---- composite alpha ---------------------------------------------------------

/// **The composite alpha a presenter asks for, over every set of modes a
/// surface could offer.**
///
/// Red when a transparent window falls back to anything (opaque, straight
/// alpha, inherit) instead of being refused, when an opaque window starts
/// taking premultiplied because it is offered, or when an opaque window
/// is refused for a surface that offers no premultiplied alpha.
#[test]
fn a_transparent_window_asks_for_premultiplied_or_nothing() {
    const MODES: [CompositeAlpha; 4] = [
        CompositeAlpha::Opaque,
        CompositeAlpha::PreMultiplied,
        CompositeAlpha::PostMultiplied,
        CompositeAlpha::Inherit,
    ];
    let mut checked = 0;
    for subset in 0..1_u32 << MODES.len() {
        let offered: Vec<_> = MODES
            .iter()
            .enumerate()
            .filter(|(bit, _)| subset & (1 << bit) != 0)
            .map(|(_, &mode)| mode)
            .collect();
        assert_eq!(
            composite_alpha_for(false, &offered),
            Some(CompositeAlpha::Opaque),
            "an opaque window is opaque whatever is offered: {offered:?}"
        );
        let premultiplied = offered.contains(&CompositeAlpha::PreMultiplied);
        assert_eq!(
            composite_alpha_for(true, &offered),
            premultiplied.then_some(CompositeAlpha::PreMultiplied),
            "a transparent window is premultiplied or refused: {offered:?}"
        );
        checked += 1;
    }
    assert_eq!(checked, 1 << MODES.len(), "every subset was checked");
}

/// `inner`, with its surface offering, on adapter `n`, the composite-alpha
/// modes `offers[n]`.
///
/// The null backend offers [`CompositeAlpha::Opaque`] alone, as a surface
/// with no compositor behind it should; a transparent window needs a
/// surface that offers more. The offer goes through the backend's own
/// recorder, so its swapchains are held to the same list its caps report.
fn alpha_instance(
    inner: crcbl_hal::null::NullInstance,
    offers: &[Vec<CompositeAlpha>],
) -> crcbl_hal::null::NullInstance {
    let recorder = inner.recorder();
    for (adapter, modes) in (0..).zip(offers) {
        recorder.offer_composite_alpha_on(crcbl_hal::AdapterId(adapter), modes);
    }
    inner
}

/// Starts and finishes an open of `target` against `instance`, as
/// [`open_null_context`] does for a headless window.
fn open_alpha_context(
    instance: crcbl_hal::null::NullInstance,
    target: crcbl_hal::SurfaceTarget,
    adapter_pin: Option<&str>,
) -> Result<(HeadlessShell, Presenter), PresentError> {
    open_alpha_context_with(instance, target, adapter_pin, Transparency::Required)
}

/// [`open_alpha_context`], with what a transparent window may fall back to.
fn open_alpha_context_with(
    instance: crcbl_hal::null::NullInstance,
    target: crcbl_hal::SurfaceTarget,
    adapter_pin: Option<&str>,
    transparency: Transparency,
) -> Result<(HeadlessShell, Presenter), PresentError> {
    let (shell, mut pending) = adapter_walk_request(adapter_pin);
    pending.target = target;
    pending.transparency = transparency;
    pending.stage = Presenter::start_device(Box::new(instance), &pending)?;
    let gpu = loop {
        if let Some(presenter) = pending.poll()? {
            break presenter;
        }
    };
    Ok((shell, gpu))
}

/// **A transparent window opens premultiplied and keeps it through a
/// resize and a pacing change; an opaque one on the same surface stays
/// opaque.**
///
/// Read from the presenter's `SwapchainConfig`, which is what every
/// rebuild's descriptor is made from, and from that descriptor itself.
/// Red when `SwapchainConfig::desc` goes back to a fixed
/// `CompositeAlpha::Opaque`, when the open ignores the target's flag, or
/// when a reconfigure path rebuilds the config without the alpha.
#[test]
fn a_transparent_window_presents_premultiplied_across_reconfigures() {
    use crcbl_hal::null::NullInstance;

    let both = || {
        alpha_instance(
            NullInstance::gpu_driven(),
            &[vec![CompositeAlpha::Opaque, CompositeAlpha::PreMultiplied]],
        )
    };
    let (_shell, mut gpu) =
        open_alpha_context(both(), wayland_target(true), None).expect("premultiplied is offered");
    assert_eq!(gpu.config.composite_alpha, CompositeAlpha::PreMultiplied);

    gpu.resize((640, 480)).expect("a resize");
    assert_eq!(gpu.config.extent, (640, 480), "the resize took");
    let before = gpu.config.present_mode;
    gpu.set_pacing(Pacing::Vsync).expect("a pacing change");
    assert_ne!(
        gpu.config.present_mode, before,
        "the pacing change rebuilt the swapchain with a new mode"
    );
    assert_eq!(
        gpu.config.composite_alpha,
        CompositeAlpha::PreMultiplied,
        "a rebuild keeps the alpha the presenter opened with"
    );
    assert_eq!(
        gpu.config.desc(gpu.surface).composite_alpha,
        CompositeAlpha::PreMultiplied,
        "the descriptor every rebuild is made from carries it"
    );
    gpu.drain().expect("nothing was submitted");
    gpu.destroy().expect("teardown");

    let (_shell, mut gpu) =
        open_alpha_context(both(), wayland_target(false), None).expect("opaque is offered");
    assert_eq!(
        gpu.config.desc(gpu.surface).composite_alpha,
        CompositeAlpha::Opaque,
        "an opaque window is not made premultiplied because it could be"
    );
    gpu.drain().expect("nothing was submitted");
    gpu.destroy().expect("teardown");
}

/// **A transparent window walks past an adapter whose surface cannot
/// composite it, and is refused by name when none can.**
///
/// Red when an adapter without premultiplied alpha is taken anyway (the
/// window drawn opaque), when the walk stops at it instead of going on,
/// and when the refusal stops naming the missing alpha, pinned or not.
#[test]
fn a_transparent_window_no_adapter_can_composite_is_refused_by_name() {
    use crcbl_hal::AdapterId;
    use crcbl_hal::null::{NullInstance, ObjectKind, Recorder};

    let opaque = vec![CompositeAlpha::Opaque];
    let both = vec![CompositeAlpha::Opaque, CompositeAlpha::PreMultiplied];
    let (_shell, mut gpu) = open_alpha_context(
        alpha_instance(
            NullInstance::gpu_driven().with_adapters(2),
            &[opaque.clone(), both],
        ),
        wayland_target(true),
        None,
    )
    .expect("the second adapter can composite the window");
    assert_eq!(gpu.adapter, AdapterId(1));
    assert_eq!(gpu.config.composite_alpha, CompositeAlpha::PreMultiplied);
    gpu.drain().expect("nothing was submitted");
    gpu.destroy().expect("teardown");

    let recorder = Recorder::new();
    let Err(refused) = open_alpha_context(
        alpha_instance(
            NullInstance::gpu_driven()
                .with_adapters(2)
                .with_recorder(recorder.clone()),
            &[opaque.clone(), opaque.clone()],
        ),
        wayland_target(true),
        None,
    ) else {
        panic!("no adapter can composite a transparent window, so none may open");
    };
    assert!(
        matches!(refused, PresentError::Unusable(NO_PREMULTIPLIED_ALPHA)),
        "{refused}"
    );
    assert_eq!(
        recorder.live_objects(ObjectKind::Surface),
        0,
        "the surface is destroyed on the way out"
    );

    let Err(pinned) = open_alpha_context(
        alpha_instance(NullInstance::gpu_driven(), &[opaque]),
        wayland_target(true),
        Some("cpu"),
    ) else {
        panic!("the pinned adapter cannot composite a transparent window");
    };
    let PresentError::AdapterPin(why) = &pinned else {
        panic!("the pin chose the adapter that could not: {pinned}");
    };
    assert!(why.to_string().contains(NO_PREMULTIPLIED_ALPHA), "{why}");
}

/// **`Transparency::Preferred` presents a transparent window opaque only when
/// no adapter can composite it, and says so.**
///
/// Red when the fallback is taken while a later adapter offers premultiplied
/// alpha, when it is not taken at all, or when `Presenter::composite_alpha`
/// reports anything but what the swapchain was built with.
#[test]
fn a_preferred_transparency_falls_back_to_opaque_only_when_it_must() {
    use crcbl_hal::AdapterId;
    use crcbl_hal::null::NullInstance;

    let opaque = vec![CompositeAlpha::Opaque];
    let both = vec![CompositeAlpha::Opaque, CompositeAlpha::PreMultiplied];
    let (_shell, mut gpu) = open_alpha_context_with(
        alpha_instance(
            NullInstance::gpu_driven().with_adapters(2),
            &[opaque.clone(), both],
        ),
        wayland_target(true),
        None,
        Transparency::Preferred,
    )
    .expect("the second adapter composites the window");
    assert_eq!(gpu.adapter, AdapterId(1), "premultiplied wins over opaque");
    assert_eq!(gpu.composite_alpha(), CompositeAlpha::PreMultiplied);
    gpu.drain().expect("nothing was submitted");
    gpu.destroy().expect("teardown");

    let (_shell, mut gpu) = open_alpha_context_with(
        alpha_instance(
            NullInstance::gpu_driven().with_adapters(2),
            &[opaque.clone(), opaque],
        ),
        wayland_target(true),
        None,
        Transparency::Preferred,
    )
    .expect("no adapter composites the window, and opaque was allowed");
    assert_eq!(gpu.adapter, AdapterId(0), "the first adapter that serves");
    assert_eq!(gpu.composite_alpha(), CompositeAlpha::Opaque);
    assert_eq!(
        gpu.config.desc(gpu.surface).composite_alpha,
        CompositeAlpha::Opaque,
        "the swapchain is built opaque"
    );
    gpu.drain().expect("nothing was submitted");
    gpu.destroy().expect("teardown");
}
