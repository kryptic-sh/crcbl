//! Opening the loop: the boot handshake, bundle seams and startup.

use super::*;

/// **A headless run opens the headless backend by name**, rather than
/// falling through to whatever the platform offers.
///
/// Asserted on the backend the shell reports, not on `is_ok`: the
/// non-headless arm also succeeds on a developer machine with a
/// compositor, so a version that ignored the flag entirely would pass an
/// `is_ok` check and open a window in CI.
#[test]
fn a_headless_run_opens_the_headless_backend_by_name() {
    let shell = open_shell::<core::convert::Infallible>(true).expect("headless always opens");
    assert_eq!(shell.backend(), crcbl_shell::ShellBackend::Headless);
}

/// **`open_window` puts the shell's event clock on the engine's.**
///
/// The line a game writing this by hand omits, because the window still
/// opens without it and nothing fails until something compares an event's
/// timestamp against the loop's own clock. Asserted through an event's
/// `time` rather than by reading the shell's clock back: the timestamp is
/// what every consumer actually sees.
#[test]
fn opening_the_window_aligns_the_shells_event_clock_with_the_engines() {
    let mut shell = crcbl_shell::HeadlessShell::new();
    let mut clock = Clock::new(true);
    // Somewhere other than zero, or an unaligned shell would pass by
    // agreeing with a clock that had never moved.
    let elapsed = clock.advance();
    assert!(elapsed > Duration::ZERO, "the clock must have moved");

    let window = open_window(
        &mut shell,
        &clock,
        &crcbl_shell::WindowDesc {
            title: "alignment",
            ..crcbl_shell::WindowDesc::default()
        },
    )
    .expect("headless always creates a window");
    shell
        .key_press(window, crcbl_core::input::KeyCode::Space)
        .expect("the window is live");

    let mut times = Vec::new();
    shell.pump(&mut |event| {
        if let ShellEvent::Key { time, .. } = event {
            times.push(time);
        }
    });
    let time = *times.first().expect("the key press is reported");
    assert_eq!(
        time,
        crcbl_core::EventTime::from_duration(elapsed),
        "the shell timestamped its event on an epoch the loop cannot compare against",
    );
}

/// **A bundle with no renderer says so, rather than passing.**
///
/// [`BareGpu`] implements neither of
/// [`GameGpu::apply_video`]/[`GameGpu::set_debug_view`], which is exactly
/// what `apps/options` and `apps/hud` do, so this is the default body under
/// test. A default that answered `Ok(())` would let
/// [`crate::settings::apply`] report a value as live that reached no frame —
/// the "not implemented arriving as passed" failure
/// [`GameGpu::counters`] refuses a default over.
#[test]
fn a_bundle_with_no_renderer_reports_unsupported_for_both_video_seams() {
    // `GpuStage` moves the process-global video convars, which other
    // tests in this binary assert on.
    let _process_video = crate::settings::process_video_test_guard();
    let mut gpu = BareGpu(FakeGpu::at((64, 64)));
    assert_eq!(
        gpu.apply_video(&crate::settings::VideoSettings::unrestricted()),
        Err(crate::settings::Unsupported)
    );
    assert_eq!(
        gpu.set_debug_view(crcbl_render::DebugView::AmbientOcclusion),
        Err(crate::settings::Unsupported)
    );
    // And that is what `apply` turns into "the next start-up reads it",
    // rather than into a refusal — the bundle is the only thing missing.
    let storage = crcbl_store::MemoryStorage::new();
    let mut stack = crcbl_store::settings::SettingsStack::from_storage(&storage);
    assert_eq!(
        crate::settings::apply(
            &mut stack,
            &format!(
                "{}.{}",
                crate::settings::VIDEO_NAMESPACE,
                crate::settings::RENDER_SCALE_KEY
            ),
            &crcbl_console::Value::Float(0.5),
            &mut crate::settings::GpuStage(&mut gpu),
        ),
        Ok(crate::settings::Applied::NextStart)
    );
}

/// **The device is asked for once, on the poll that first learns the size.**
///
/// The browser's configure handshake: a `<canvas>` has no size until the
/// document lays it out, and a swapchain cannot be created without one, so a
/// shell that has not reported a size must leave start-up parked rather than
/// request one at a guessed extent. Counted rather than inferred from the
/// stage, because "parked" and "asked twice" are different bugs and only the
/// count tells them apart.
#[test]
fn start_up_parks_until_the_window_reports_a_size_then_asks_once() {
    REQUESTS.with(|n| n.set(0));
    let mut shell = crcbl_shell::HeadlessShell::new();
    let window = shell
        .create_window(&crcbl_shell::WindowDesc::default())
        .expect("headless always creates a window");

    let asked_for = GpuOptions {
        backend: Some(GpuBackend::Null),
        pacing: Pacing::Off,
        headless: true,
    };
    let mut boot: PolledBoot<crcbl_shell::HeadlessShell, FakeGpu> =
        PolledBoot::request(Box::new(shell), window, Clock::new(true), asked_for, ());

    // `HeadlessShell` delays the first configure by a pump or two, exactly
    // as a compositor does.
    let mut polls = 0;
    let booted = loop {
        polls += 1;
        assert!(polls < 64, "the configure never arrived");
        if let Some(booted) = boot.poll::<LoopError>().expect("no failure") {
            break booted;
        }
    };

    assert!(polls > 1, "the fixture handed over a size immediately");
    assert_eq!(
        REQUESTS.with(std::cell::Cell::get),
        1,
        "the device must be asked for exactly once",
    );
    // And asked for what the caller said. The polled path is the browser's,
    // and it is the one where a dropped field would never be noticed: no CLI
    // reaches it, so `Auto` is what it would carry either way.
    assert_eq!(
        REQUESTED.with(std::cell::Cell::get),
        asked_for,
        "start-up requested a device the caller did not ask for",
    );
    assert_eq!(
        booted.gpu.extent(),
        booted
            .shell
            .window_state(window)
            .expect("the window is live")
            .size()
            .map(|size| (size.width, size.height))
            .expect("the window has a size by now"),
        "the swapchain was left at a size the window no longer has",
    );
}

/// **Polling after the parts were handed over is refused, not repeated.**
///
/// A caller that keeps polling would otherwise request a second device and
/// leak the first.
#[test]
fn a_boot_that_already_finished_refuses_to_start_again() {
    REQUESTS.with(|n| n.set(0));
    let mut shell = crcbl_shell::HeadlessShell::new();
    let window = shell
        .create_window(&crcbl_shell::WindowDesc::default())
        .expect("headless always creates a window");
    let mut boot: PolledBoot<crcbl_shell::HeadlessShell, FakeGpu> = PolledBoot::request(
        Box::new(shell),
        window,
        Clock::new(true),
        GpuOptions::default(),
        (),
    );

    let mut polls = 0;
    while boot.poll::<LoopError>().expect("no failure").is_none() {
        polls += 1;
        assert!(polls < 64, "start-up never finished");
    }

    let error = boot
        .poll::<LoopError>()
        .expect_err("a second hand-over is a caller bug");
    assert!(
        matches!(error, LoopError::Gpu(GpuError::Unusable(_))),
        "{error}"
    );
    assert_eq!(
        REQUESTS.with(std::cell::Cell::get),
        1,
        "polling again asked for another device",
    );
}

/// **A start-up that failed stays failed.**
///
/// The subtle half of the state machine, and the one the success path cannot
/// reach: when the device request errors, the stage was already moved to
/// `Done` by the `mem::replace` above it, and the shell is still here. A
/// machine that put itself back would request a second device on the very
/// next frame — once per frame, forever, against a backend that has already
/// said no.
#[test]
fn a_start_up_that_failed_does_not_ask_for_another_device_next_frame() {
    REQUESTS.with(|n| n.set(0));
    REQUESTS_FAIL.with(|f| f.set(true));
    let mut shell = crcbl_shell::HeadlessShell::new();
    let window = shell
        .create_window(&crcbl_shell::WindowDesc::default())
        .expect("headless always creates a window");
    let mut boot: PolledBoot<crcbl_shell::HeadlessShell, FakeGpu> = PolledBoot::request(
        Box::new(shell),
        window,
        Clock::new(true),
        GpuOptions::default(),
        (),
    );

    let mut polls = 0;
    let failure = loop {
        polls += 1;
        assert!(polls < 64, "the configure never arrived");
        if let Err(error) = boot.poll::<LoopError>() {
            break error;
        }
    };
    assert!(matches!(failure, LoopError::Gpu(_)), "{failure}");
    assert_eq!(REQUESTS.with(std::cell::Cell::get), 1);

    // Three more frames of an outer loop that did not notice.
    REQUESTS_FAIL.with(|f| f.set(false));
    for _ in 0..3 {
        let error = boot
            .poll::<LoopError>()
            .expect_err("a failed start-up must stay failed");
        assert!(
            matches!(error, LoopError::Gpu(GpuError::Unusable(_))),
            "{error}"
        );
    }
    assert_eq!(
        REQUESTS.with(std::cell::Cell::get),
        1,
        "a failed start-up asked for another device",
    );
}

/// The whole join, against the null backend: shell → surface → device →
/// swapchain → acquire → submit → present → teardown.
#[test]
fn the_join_runs_end_to_end_on_the_null_backend() {
    // Opening a context applies the process-global video convars, which
    // other tests in this binary assert on.
    let _process_video = crate::settings::process_video_test_guard();
    use crcbl_hal::CommandEncoderDesc;
    use crcbl_shell::{HeadlessShell, WindowDesc};

    let mut shell = HeadlessShell::new();
    let window = shell
        .create_window(&WindowDesc::default())
        .expect("headless always creates a window");
    let mut events = 0;
    let extent = wait_for_configure(&mut shell, window, &mut |_| events += 1).expect("configured");

    let mut gpu = GpuContext::open(
        &shell,
        window,
        extent,
        &GpuContextDesc {
            label: "engine test",
            backend: Some(GpuBackend::Null),
            ..GpuContextDesc::default()
        },
    )
    .expect("the null backend opens everywhere");
    assert_eq!(gpu.extent(), extent);

    for _ in 0..4 {
        let Some(acquired) = gpu.acquire().expect("acquire") else {
            continue;
        };
        let encoder = gpu.device().create_command_encoder(&CommandEncoderDesc {
            label: Some("engine test"),
            queue: gpu.queue(),
        });
        let command_buffer = encoder.finish().expect("an empty command buffer");
        assert_eq!(
            gpu.submit_and_present(&acquired, command_buffer)
                .expect("present"),
            FrameOutcome::Presented,
        );
    }

    gpu.resize((640, 480)).expect("resize");
    assert_eq!(
        gpu.acquire().expect("acquire").map(|f| f.extent),
        Some((640, 480))
    );
    gpu.destroy().expect("teardown");
    shell.destroy_window(window).expect("the window goes away");
}

/// **`--exec` lines run in [`Loop::new`], on a headless run, before the
/// first frame.**
///
/// The headless half is the point: a headless run reads no settings file
/// and so runs no autoexec, and these lines are the only way such a run —
/// a frame-budget measurement — can set a console variable. So the check
/// runs over [`hosted_config`], which is headless, and reads the console
/// log with no frame stepped: a loop that ran them lazily on its first
/// frame, or not at all without a settings file, fails here.
#[test]
fn exec_lines_run_on_a_headless_run_before_the_first_frame() {
    let logs = crcbl_core::log::capture();
    let mut shell = crcbl_shell::HeadlessShell::new();
    let window = shell
        .create_window(&crcbl_shell::WindowDesc::default())
        .expect("headless always creates a window");
    let engine: Loop<_, FakeGame> = Loop::new(
        Booted {
            shell: Box::new(shell),
            window,
            gpu: FakeGpu::at((640, 480)),
            clock_source: Clock::new(true),
            events: 0,
        },
        FakeGame::default(),
        LoopConfig {
            exec: vec!["echo from the command line".to_owned()],
            ..hosted_config(Some(1))
        },
    );
    assert!(engine.game.draws.is_empty(), "no frame has run yet");
    let printed: Vec<String> = logs
        .records()
        .into_iter()
        .filter(|record| record.target == crcbl_core::log::console::CONSOLE_TARGET)
        .map(|record| record.message)
        .collect();
    assert_eq!(printed, ["from the command line", "--exec: 1 line"]);
}
