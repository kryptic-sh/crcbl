//! Window lifecycle: sizes, modes, close, resize and destruction.

use super::*;

/// **`--size` names pixels and the window request is logical**, and the
/// conversion is at scale 1 rather than at the display's factor.
///
/// That is the whole content of the helper and it is easy to "fix" into a
/// bug: converting at the real scale factor would make a `--size 1920x1080`
/// run open a 960×540 window on a 2× display, and the headless offscreen
/// ring — which renders at exactly the extent that was asked for — would
/// then frame a different scene from the windowed run it is supposed to
/// match.
#[test]
fn a_requested_size_is_taken_as_pixels_and_a_missing_one_falls_back() {
    assert_eq!(requested_window_size(None), DEFAULT_WINDOW_SIZE);
    assert_eq!(
        requested_window_size(Some(crcbl_shell::PhysicalSize::new(1920, 1080))),
        crcbl_shell::LogicalSize::new(1920.0, 1080.0),
        "the number the command line gave, unscaled",
    );
}

/// **Toggling reads the window's mode back rather than remembering it.**
///
/// A loop that tracked its own idea of fullscreen would invert a state the
/// compositor never entered, and the key would then work every other press.
/// Asserted by toggling twice and requiring the request to come back to
/// where it started — which a remembered flag also does, so the third
/// toggle is the one that matters: it must ask for borderless again.
#[test]
fn toggling_the_mode_asks_for_the_opposite_of_what_the_window_is_in() {
    let (mut shell, window) = shell();
    assert_eq!(
        ModeRequest::mode(&shell, window),
        Some(DisplayMode::Windowed)
    );

    ModeRequest::toggle(&mut shell, window).expect("the window is live");
    assert!(
        ModeRequest::mode(&shell, window)
            .expect("the window is live")
            .is_borderless(),
        "the first toggle must ask for borderless",
    );

    ModeRequest::toggle(&mut shell, window).expect("the window is live");
    assert_eq!(
        ModeRequest::mode(&shell, window),
        Some(DisplayMode::Windowed),
        "the second must come back",
    );

    ModeRequest::toggle(&mut shell, window).expect("the window is live");
    assert!(
        ModeRequest::mode(&shell, window)
            .expect("the window is live")
            .is_borderless(),
        "the third must ask for borderless again",
    );
}

/// **A refused request is reported, and `mode` keeps saying what the window
/// system actually did.**
///
/// The property the whole type exists for. `HeadlessShell` accepts
/// `set_mode(Borderless)` and then stays `Windowed`, which is exactly what a
/// tiling window manager or a browser with no `requestFullscreen` shim does
/// — so a loop that reported its *request* would tell the player it went
/// fullscreen when nothing happened.
#[test]
fn a_refused_mode_request_is_noticed_and_the_reported_mode_stays_honest() {
    let (mut shell, window) = shell();
    shell
        .resize(window, crcbl_shell::PhysicalSize::new(320, 240))
        .expect("the window is live");
    shell.pump(&mut |_| {});

    let mut request = ModeRequest::new();
    request.check(&shell, window);
    assert!(request.honoured, "a configured window starts out agreeing");

    ModeRequest::toggle(&mut shell, window).expect("the shell accepts the request");
    shell.pump(&mut |_| {});
    request.check(&shell, window);
    assert!(
        !request.honoured,
        "the refusal went unnoticed, so it would never be logged",
    );
    assert_eq!(
        ModeRequest::mode(&shell, window),
        Some(DisplayMode::Windowed),
        "mode() reported the request rather than what the window actually is",
    );

    // Latched: checking again must not flip it back, or the loop logs the
    // same refusal on every frame forever.
    request.check(&shell, window);
    assert!(!request.honoured);
}

/// **A run that ended fullscreen says so, even though closing the window is
/// what ended it.**
///
/// Accepting a close request destroys the window, and the summary is built
/// afterwards — so [`ModeRequest::mode`] has nothing left to read and
/// answers `None`, which is the honest shape and not a summary: a caller
/// that unwrapped it into `Windowed` would say the same words a genuinely
/// windowed run uses. That is every session a player ended the ordinary way:
/// the whole run borderless, the summary line saying windowed, and nothing
/// downstream able to tell it from the truth.
#[test]
fn the_mode_a_finished_run_reports_survives_the_window_it_was_read_from() {
    let (mut shell, window) = shell();
    shell
        .resize(window, crcbl_shell::PhysicalSize::new(320, 240))
        .expect("the window is live");

    let mut request = ModeRequest::new();
    ModeRequest::toggle(&mut shell, window).expect("the shell accepts the request");
    // `HeadlessShell` delivers the fullscreen configure a few pumps later,
    // exactly as a compositor does.
    for _ in 0..8 {
        shell.pump(&mut |_| {});
        request.check(&shell, window);
    }
    assert!(
        request.honoured(),
        "the window never went borderless, so the rest of this proves nothing"
    );
    assert!(
        ModeRequest::mode(&shell, window)
            .expect("the window is live")
            .is_borderless()
    );

    // What accepting a close request does, one layer down.
    shell.destroy_window(window).expect("the window is live");
    assert!(
        ModeRequest::mode(&shell, window).is_none(),
        "a dead window must not read as an invented Windowed"
    );
    assert!(
        request.mode_at_exit(&shell, window).is_borderless(),
        "the summary would have called a fullscreen session windowed"
    );
}

/// **Quitting is idempotent at the engine boundary**: a close answered
/// twice, one already refused, and one nobody asked for all close the
/// window without an error — while the seam itself still refuses a reply to
/// a question nobody is asking.
#[test]
fn accepting_a_close_twice_or_unasked_still_closes_the_window() {
    use crcbl_shell::{HeadlessShell, WindowDesc};

    let open = |shell: &mut HeadlessShell| {
        shell
            .create_window(&WindowDesc::default())
            .expect("headless always creates a window")
    };
    let closed = |shell: &HeadlessShell, window| {
        matches!(
            shell.window_state(window),
            Err(ShellError::InvalidWindow { .. })
        )
    };
    let mut shell = HeadlessShell::new();

    // Asked twice, answered twice: the second answer finds it gone.
    let window = open(&mut shell);
    shell.request_close(window).expect("live");
    shell.request_close(window).expect("live");
    accept_close(&mut shell, window).expect("the first answer closes it");
    accept_close(&mut shell, window).expect("the second finds it closed");
    assert!(closed(&shell, window));

    // Refused, then the game decides to quit after all.
    let window = open(&mut shell);
    shell.request_close(window).expect("live");
    shell
        .reply_close_request(window, CloseReply::Keep)
        .expect("an outstanding request takes a reply");
    assert!(
        matches!(
            shell.reply_close_request(window, CloseReply::Close),
            Err(ShellError::NoPendingCloseRequest { .. })
        ),
        "the seam no longer refuses a reply to nothing",
    );
    accept_close(&mut shell, window).expect("the quit stands");
    assert!(closed(&shell, window));

    // Never asked at all.
    let window = open(&mut shell);
    accept_close(&mut shell, window).expect("an unasked quit closes it");
    assert!(closed(&shell, window));
}

#[test]
fn pending_records_the_last_size_and_every_flag() {
    use crcbl_shell::{HeadlessShell, WindowDesc};

    let mut shell = HeadlessShell::new();
    let window = shell
        .create_window(&WindowDesc::default())
        .expect("headless always creates a window");
    let mut pending = Pending::default();
    pending.observe(&ShellEvent::Resized {
        window,
        size: PhysicalSize::new(100, 50),
        scale_factor: 1.0,
    });
    pending.observe(&ShellEvent::Resized {
        window,
        size: PhysicalSize::new(200, 100),
        scale_factor: 1.0,
    });
    pending.observe(&ShellEvent::CloseRequested { window });
    assert_eq!(pending.count, 3);
    assert_eq!(pending.resized, Some(PhysicalSize::new(200, 100)));
    assert!(pending.close_requested);
    assert!(!pending.destroyed);
}

/// A window destroyed in answer to a close request is already gone; every
/// other exit still owns one.
#[test]
fn only_a_live_window_needs_destroying() {
    assert!(ExitReason::FrameBudget.window_survives());
    assert!(ExitReason::Failed.window_survives());
    assert!(!ExitReason::CloseRequested.window_survives());
    assert!(!ExitReason::WindowDestroyed.window_survives());
}

/// **A resize reaches the GPU before the frame that follows it**, and that
/// ordering is load-bearing on one backend in a way no gate would catch.
///
/// [`Loop::frame_body`] pumps events, calls [`GpuSurface::resize`] for a
/// pending size, and only then calls [`GameGpu::frame`]. On `crcbl-vk` a
/// frame drawn at a stale extent comes back `VK_SUBOPTIMAL_KHR`, and
/// `crcbl-mtl` reads the layer — both notice. **`crcbl-webgpu` cannot.** A
/// canvas context is sized by `canvas.width`/`canvas.height` rather than by
/// anything `configure()` carries, so that backend answers
/// `AcquiredFrame::extent` from the last configure it was handed and reports
/// `suboptimal: false` unconditionally; the `acquired.extent` check in
/// [`GpuContext::acquire`] compares the mirror against itself. Move the
/// resize below the frame and the browser renders one frame at the previous
/// size with every other gate still green.
///
/// The observable is the extent the fake **held when `frame` ran**, not the
/// one it ended on: both orderings leave the same extent behind afterwards,
/// which is exactly why an end-state assertion would pass either way.
#[test]
fn a_resize_reaches_the_gpu_before_the_frame_that_follows_it() {
    let mut shell = crcbl_shell::HeadlessShell::new();
    let window = shell
        .create_window(&crcbl_shell::WindowDesc::default())
        .expect("headless always creates a window");
    shell
        .resize(window, PhysicalSize::new(800, 450))
        .expect("the window was just created");

    let mut engine: Loop<_, FakeGame> = Loop::new(
        Booted {
            shell: Box::new(shell),
            window,
            gpu: FakeGpu::at((640, 480)),
            clock_source: Clock::new(true),
            events: 0,
        },
        FakeGame::default(),
        hosted_config(None),
    );
    assert_eq!(
        engine.frame_body().expect("the fake never fails"),
        Flow::Continue
    );
    assert_eq!(
        engine.gpu.frame_extents,
        vec![(800, 450)],
        "the frame after a resize has to run at the new extent; running it at (640, 480)              means the resize landed after the frame it belongs to"
    );
}

/// **A resize the compositor delivered reaches the swapchain.**
#[test]
fn a_resize_observed_by_the_loop_reaches_the_swapchain() {
    let mut engine = hosted(None);
    let window = engine.window();
    engine.frame().expect("the fake never fails");

    engine
        .shell_mut()
        .resize(window, PhysicalSize::new(320, 200))
        .expect("the window is live");
    engine.frame().expect("the fake never fails");

    assert_eq!(engine.extent(), (320, 200));
}

/// **A window destroyed and a close requested in one pump ends as destroyed**,
/// because destruction is the one that leaves no window to answer.
#[test]
fn a_destroyed_and_close_requested_batch_ends_as_window_destroyed() {
    let mut engine = hosted(None);
    let window = engine.window();
    engine.frame().expect("the fake never fails");

    engine
        .shell_mut()
        .request_close(window)
        .expect("the window is live");
    engine
        .shell_mut()
        .destroy_window(window)
        .expect("the window is live");
    let flow = engine.frame().expect("the fake never fails");
    assert_eq!(
        flow,
        Flow::Stop(ExitReason::WindowDestroyed),
        "the destroyed check must win over the close request in the same batch"
    );
}

/// **A fullscreen key and a destroyed window in one pump ends as destroyed,
/// with the mode the key asked for written through the fallback path.**
///
/// The toggle runs before the destroyed check, so the key's display mode still
/// reaches the settings stack; a window that is gone makes the settings stage
/// answer `Unsupported`, which is the fallback that writes the value.
#[test]
fn a_fullscreen_key_and_a_destroyed_window_in_one_pump_ends_as_destroyed() {
    let mut engine = hosted(None);
    let window = engine.window();
    engine.frame().expect("the fake never fails");

    engine
        .shell_mut()
        .key(window, FULLSCREEN_KEY, crcbl_shell::ButtonState::Pressed)
        .expect("the window is live");
    engine
        .shell_mut()
        .destroy_window(window)
        .expect("the window is live");
    let flow = engine.frame().expect("the fake never fails");
    assert_eq!(
        flow,
        Flow::Stop(ExitReason::WindowDestroyed),
        "the fullscreen key did not end the run as a destroyed window"
    );
    assert_eq!(
        crate::settings::display_mode(&engine.console.host_mut().stack()),
        Some(DisplayMode::Borderless { monitor: None }),
        "the fullscreen key did not run before the destroyed check"
    );
    assert!(
        !engine.confirm.is_showing(),
        "a mode a dead window cannot honour left a prompt waiting"
    );
}
