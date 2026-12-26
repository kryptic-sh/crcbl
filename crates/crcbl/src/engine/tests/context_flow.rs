//! `GpuContext` creation and present-error mapping.

use super::*;

/// The browser's start-up shape, driven on a headless shell with the null
/// backend: `request_open` never blocks, and polling it produces exactly
/// the context `open` would have produced.
///
/// **A game's `desc` keeps its own half and takes the run's.**
///
/// The shape every sample's `desc` is written in: the label and the features
/// are the game's and survive, the backend and the pacing come from the
/// command line, and the optional features it does *not* name stay the
/// engine's default rather than being cleared by the update syntax.
#[test]
fn a_gpu_options_becomes_the_run_s_half_of_a_desc() {
    let gpu = GpuOptions {
        backend: Some(GpuBackend::Null),
        pacing: Pacing::Off,
        headless: false,
    };
    let desc = GpuContextDesc {
        label: "a game",
        ..GpuContextDesc::from(gpu)
    };
    assert_eq!(desc.label, "a game");
    assert_eq!(desc.backend, Some(GpuBackend::Null));
    assert_eq!(desc.pacing, Pacing::Off);
    assert_eq!(
        desc.optional_features,
        GpuContextDesc::default().optional_features,
        "the features a game did not name are still the engine's",
    );

    let defaults = GpuContextDesc::from(GpuOptions::default());
    assert_eq!(defaults.backend, None, "None is 'you pick', and is default");
    assert_eq!(defaults.pacing, Pacing::Auto);
    assert!(
        matches!(defaults.settings, SettingsSource::Platform),
        "a windowed run reads the player's file",
    );

    let headless = GpuContextDesc::from(GpuOptions {
        headless: true,
        ..GpuOptions::default()
    });
    assert!(
        matches!(headless.settings, SettingsSource::None),
        "a headless run reads no settings file",
    );
}

/// `open` itself is this loop with a `yield_now` in it, so a break in the
/// state machine breaks both — which is the point of having only one.
#[test]
fn a_gpu_context_can_be_opened_by_polling_instead_of_blocking() {
    // Opening a context applies the process-global video convars, which
    // other tests in this binary assert on.
    let _process_video = crate::settings::process_video_test_guard();
    use crcbl_shell::{HeadlessShell, WindowDesc};

    let mut shell = HeadlessShell::new();
    let window = shell
        .create_window(&WindowDesc::default())
        .expect("headless always creates a window");

    let mut pending = GpuContext::request_open(
        &shell,
        window,
        (320, 240),
        &GpuContextDesc {
            label: "polled open",
            backend: Some(GpuBackend::Null),
            ..GpuContextDesc::default()
        },
    )
    .expect("the null backend is always registered");

    let mut polls = 0;
    let mut gpu = loop {
        polls += 1;
        assert!(polls < 64, "the null backend must not poll forever");
        if let Some(context) = pending.poll().expect("nothing here can fail") {
            break context;
        }
    };
    assert_eq!(gpu.extent(), (320, 240));
    assert_eq!(
        gpu.device().backend(),
        crcbl_hal::BackendKind::Null,
        "the backend asked for by value is the one that opened"
    );

    // Polling a spent request is a caller bug, not a second context.
    let error = pending.poll().expect_err("the context was already taken");
    assert!(matches!(error, GpuError::Unusable(_)), "{error}");

    gpu.drain().expect("nothing was submitted");
    gpu.destroy()
        .expect("teardown is in the seam's stated order");
}

/// **Every refusal the presenter makes reaches a game as the [`GpuError`]
/// it was before the presenter existed**, carrying the same value.
///
/// A game's `match` on `GpuError::Surface` or `GpuError::Unusable` is
/// written against variants the presenter now produces under other names;
/// a mapping that put one onto the wrong variant would compile and send a
/// lost device or a refused window down the wrong arm. Every variant is
/// listed by hand, so a variant added to `PresentError` without a mapping
/// fails to compile in the `From` impl and a mapping that is wrong fails
/// here.
#[test]
fn every_present_error_lands_on_the_gpu_error_of_its_name() {
    let pin_miss = crate::adapter::select(Some("virtual"), &[])
        .expect_err("nothing is enumerated, so no pin can name an adapter");
    let backend = crate::backend::GpuError::NoBackend {
        tried: "vulkan".into(),
        last: "no driver".into(),
    };
    let cases = [
        (PresentError::NoBackend(backend), "NoBackend"),
        (PresentError::Unusable("no graphics queue"), "Unusable"),
        (PresentError::AdapterPin(pin_miss.clone()), "AdapterPin"),
        (PresentError::Hal(HalError::OutOfHostMemory), "Hal"),
        (
            PresentError::Surface(SurfaceError::Hal(HalError::DeviceLost("reset".into()))),
            "Surface",
        ),
    ];
    for (present, name) in cases {
        let said = present.to_string();
        let error = GpuError::from(present);
        let landed = match &error {
            GpuError::NoBackend(crate::backend::GpuError::NoBackend { tried, last }) => {
                assert_eq!((tried.as_str(), last.as_str()), ("vulkan", "no driver"));
                "NoBackend"
            }
            GpuError::Unusable(what) => {
                assert_eq!(*what, "no graphics queue");
                "Unusable"
            }
            GpuError::AdapterPin(miss) => {
                assert_eq!(*miss, pin_miss);
                "AdapterPin"
            }
            GpuError::Hal(HalError::OutOfHostMemory) => "Hal",
            GpuError::Surface(SurfaceError::Hal(HalError::DeviceLost(why))) => {
                assert_eq!(why, "reset");
                "Surface"
            }
            other => panic!("{name} landed on {other:?}"),
        };
        assert_eq!(landed, name, "{said}");
        assert_eq!(error.to_string(), said, "the message is the presenter's");
    }
}
