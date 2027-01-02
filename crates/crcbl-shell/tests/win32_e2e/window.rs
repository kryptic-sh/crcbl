//! Capabilities, the window lifecycle, modes, monitors and focus.

use crcbl_shell::{
    DisplayMode,
    PhysicalRect,
    ShellCaps,
    ShellError,
    ShellEvent,
    WindowDesc,
};

use super::desktop;
use super::harness::{
    SIZE,
    Session,
};

// ---------------------------------------------------------------------------
// Connection and capabilities
// ---------------------------------------------------------------------------

/// The registry hands out a Win32 shell, and its capability set is this
/// platform's rather than a convenient one.
///
/// The in-crate suite asserts the same bits against `Win32Shell`; what is new
/// here is the path — `open_backend` and `dyn Shell`, which is what a consumer
/// gets — and that the methods each bit claims are reachable through it.
#[test]
#[ignore = "needs a Windows desktop; run tests/run-win32-e2e.ps1"]
fn the_backend_is_reachable_by_name_and_is_win32_shaped() {
    let mut session = Session::open();
    let window = session.window("caps");
    let caps = session.shell.caps();

    for present in [
        ShellCaps::MULTI_WINDOW,
        ShellCaps::EVENT_WAIT,
        ShellCaps::WINDOW_POSITION,
        // Set where X11's is conditional: there is no window manager to be
        // absent, so a windowed window is decorated by the system, always.
        ShellCaps::SERVER_DECORATIONS,
        ShellCaps::FRACTIONAL_SCALE,
        // Also unconditional here, and for the same reason — `WM_SIZING` is
        // answered by this process rather than requested of another one.
        ShellCaps::ASPECT_HINT_HONORED,
        ShellCaps::POINTER_LOCK,
        ShellCaps::POINTER_CONFINE,
        ShellCaps::POINTER_WARP,
        ShellCaps::CLIPBOARD,
        ShellCaps::DRAG_DROP,
        // Dead keys, which the dead-key test in `input` proves.
        ShellCaps::TEXT_COMPOSE,
        // The input method's path, written and not yet proven here.
        ShellCaps::TEXT_IME,
        // Stock `user32` cursors, answered from `WM_SETCURSOR`.
        ShellCaps::CURSOR_SHAPE,
    ] {
        assert!(caps.contains(present), "{present:?} is implemented");
    }
    assert!(
        caps.contains(ShellCaps::RAW_POINTER_MOTION),
        "RegisterRawInputDevices was refused on this runner, which is a finding about the runner"
    );
    assert!(caps.has_mouselook(), "both halves, which is the point");

    assert!(
        caps.contains(ShellCaps::TOUCH),
        "WM_POINTER touch, which the finger tests in `input` prove"
    );
    assert!(
        !caps.contains(ShellCaps::HW_UPSCALE),
        "a plain HWND presents at its own size"
    );

    // Latched, as implementor obligation 3 requires — across a mode change,
    // which is the one thing on this platform that could plausibly move one.
    session
        .shell
        .set_mode(window, DisplayMode::Borderless { monitor: None })
        .expect("set_mode");
    for _ in 0..10 {
        session.pump();
        assert_eq!(session.shell.caps(), caps, "caps are latched at open");
    }
}

// ---------------------------------------------------------------------------
// The window lifecycle, judged by the system rather than by the backend
// ---------------------------------------------------------------------------

/// The P0.4 contract on a platform that knew the answer before it was asked, and
/// the size it reports is the one the *system* reports.
#[test]
#[ignore = "needs a Windows desktop; run tests/run-win32-e2e.ps1"]
fn a_window_is_configured_on_the_first_pump_at_the_size_the_system_reports() {
    let mut session = Session::open();
    let window = session
        .shell
        .create_window(&WindowDesc {
            title: "unconfigured",
            size: SIZE,
            ..WindowDesc::default()
        })
        .expect("create_window");
    session.windows.push(window);

    let state = session.shell.window_state(window).expect("state");
    assert!(!state.is_configured(), "no event has been delivered yet");
    assert_eq!(state.size(), None);
    assert_eq!(state.scale_factor(), None);
    assert_eq!(state.effective_mode(), None);

    // The surface target, by contrast, exists immediately — `CreateWindowExW`
    // has already returned an `HWND`, and only the *swapchain* has to wait.
    let hwnd = session.hwnd(window);
    assert!(!hwnd.is_null());

    session.pump();
    let state = session.shell.window_state(window).expect("state");
    assert!(
        state.is_configured(),
        "Win32 answers on the first pump: {:?}",
        session.names()
    );
    assert_eq!(
        session
            .events
            .iter()
            .filter(|event| matches!(event, ShellEvent::Resized { .. }))
            .count(),
        1,
        "one Resized, and nothing invented around it: {:?}",
        session.names()
    );

    // The two numbers the whole seam rests on, each compared against what the
    // system tells anybody who asks rather than against what the backend
    // remembers telling us.
    let client = desktop::client_rect(hwnd);
    let size = state.size().expect("configured");
    assert_eq!(
        (
            i32::try_from(size.width).expect("a client area fits in an i32"),
            i32::try_from(size.height).expect("a client area fits in an i32"),
        ),
        (client.width(), client.height()),
        "the reported size is GetClientRect's, not a remembered request; the window is at {:?}",
        desktop::window_rect(hwnd)
    );
    let dpi = desktop::dpi(hwnd);
    assert!(
        (state.scale_factor().expect("configured")
            - f64::from(dpi) / f64::from(desktop::DEFAULT_DPI))
        .abs()
            < f64::EPSILON,
        "the scale factor is GetDpiForWindow({dpi}) over 96, and the process is per-monitor-v2 \
         aware because opening the shell made it so"
    );
}

/// A storm of resizes is delivered as **one** event carrying the final size.
///
/// The coalescing the module documents, through the real queue rather than
/// through the arithmetic. It is what makes a three-second drag of a window edge
/// deliver one `Resized` instead of a few hundred, and the intermediate sizes it
/// discards are the record of frames that were never drawn.
///
/// A burst rather than a real drag because CI has nobody to hold a mouse button;
/// what the two have in common is the thing under test — many `WM_SIZE`s
/// recorded before anything drains them.
#[test]
#[ignore = "needs a Windows desktop; run tests/run-win32-e2e.ps1"]
fn a_burst_of_resizes_from_outside_is_delivered_as_one_event() {
    /// How many sizes to push through before pumping. Small enough that every
    /// one of them fits on a 1024×768 desktop.
    const STEPS: i32 = 64;
    let mut session = Session::open();
    let window = session.window("resize storm");
    let hwnd = session.hwnd(window);
    session.take_names();

    for step in 0..STEPS {
        desktop::resize(hwnd, 320 + step * 4, 240 + step * 3);
    }
    let final_client = desktop::client_rect(hwnd);
    session.pump_until("the resize", |session| {
        session
            .events
            .iter()
            .any(|event| matches!(event, ShellEvent::Resized { .. }))
    });

    let sizes: Vec<_> = session
        .events
        .iter()
        .filter_map(|event| match event {
            ShellEvent::Resized { size, .. } => Some(*size),
            _ => None,
        })
        .collect();
    assert_eq!(
        sizes.len(),
        1,
        "{STEPS} resizes, one event: {sizes:?} out of {:?}",
        session.names()
    );
    assert_eq!(
        (
            i32::try_from(sizes[0].width).expect("a client area fits in an i32"),
            i32::try_from(sizes[0].height).expect("a client area fits in an i32"),
        ),
        (final_client.width(), final_client.height()),
        "the one event carries the size the window ended at, which is the only size any frame \
         would have been rendered at"
    );
}

/// Borderless covers a monitor, and going back restores the windowed placement
/// **exactly** — position included.
///
/// The position is not in the seam, so it is read from the system. That is the
/// point: "restores the windowed placement" is a claim about a rectangle nobody
/// but Windows remembers, and a backend that restored the size and forgot the
/// origin would satisfy every in-seam assertion and still walk a window across
/// the desktop once per mode flip.
#[test]
#[ignore = "needs a Windows desktop; run tests/run-win32-e2e.ps1"]
fn borderless_covers_a_monitor_and_windowed_restores_the_exact_placement() {
    let mut session = Session::open();
    let window = session.window("mode");
    let hwnd = session.hwnd(window);
    let windowed = desktop::window_rect(hwnd);
    let windowed_size = session
        .shell
        .window_state(window)
        .expect("state")
        .size()
        .expect("configured");

    session
        .shell
        .set_mode(window, DisplayMode::Borderless { monitor: None })
        .expect("set_mode");
    session.pump_until("the borderless configuration", |session| {
        session
            .shell
            .window_state(window)
            .is_ok_and(|state| state.mode_request_honoured())
    });

    // **This is the one backend where the answer is never "no".** There is no
    // window manager to refuse a style change this process makes to its own
    // window, which is exactly why the X11 suite has a branch here and this does
    // not.
    let state = session.shell.window_state(window).expect("state");
    let effective = state.effective_mode().expect("configured");
    assert!(
        effective.is_borderless(),
        "nothing on this platform can refuse it: {effective:?}"
    );
    let landed = match effective {
        DisplayMode::Borderless {
            monitor: Some(monitor),
        } => monitor,
        other => panic!("the effective mode names the monitor it landed on, not {other:?}"),
    };
    let bounds = session
        .shell
        .monitor(landed)
        .expect("the mode names a live monitor")
        .bounds;
    assert_eq!(
        desktop::window_rect(hwnd),
        desktop::Rect {
            left: bounds.x,
            top: bounds.y,
            right: bounds.x + i32::try_from(bounds.width).expect("a monitor fits in an i32"),
            bottom: bounds.y + i32::try_from(bounds.height).expect("a monitor fits in an i32"),
        },
        "borderless is the monitor's whole rectangle; the virtual screen is {:?}",
        desktop::virtual_screen()
    );

    session
        .shell
        .set_mode(window, DisplayMode::Windowed)
        .expect("set_mode");
    session.pump_until("the windowed configuration", |session| {
        session
            .shell
            .window_state(window)
            .is_ok_and(|state| state.effective_mode() == Some(DisplayMode::Windowed))
    });
    assert_eq!(
        desktop::window_rect(hwnd),
        windowed,
        "the windowed placement is restored exactly — origin as well as size"
    );
    assert_eq!(
        session.shell.window_state(window).expect("state").size(),
        Some(windowed_size),
        "and the client area with it"
    );
}

/// A window hidden while borderless stays hidden across a second borderless
/// request and across the windowed restore.
///
/// `WS_VISIBLE` is live state, never the snapshot captured at the first
/// borderless entry: the second request must not re-show the window, and the
/// restore must not either — `SetWindowPlacement` re-shows according to
/// `showCmd`.
#[test]
#[ignore = "needs a Windows desktop; run tests/run-win32-e2e.ps1"]
fn a_hidden_window_stays_hidden_across_a_second_borderless_request_and_back() {
    let mut session = Session::open();
    let window = session.window("hidden across modes");

    session
        .shell
        .set_mode(window, DisplayMode::Borderless { monitor: None })
        .expect("set_mode");
    session.pump_until("the borderless configuration", |session| {
        session
            .shell
            .window_state(window)
            .is_ok_and(|state| state.mode_request_honoured())
    });

    session
        .shell
        .set_visible(window, false)
        .expect("set_visible");
    session.pump();
    assert!(
        !session.shell.window_state(window).expect("state").visible,
        "hiding while borderless takes effect"
    );

    // **The regression:** a second borderless request read the `WS_VISIBLE`
    // bit from the first entry's snapshot and showed the window again.
    session
        .shell
        .set_mode(window, DisplayMode::Borderless { monitor: None })
        .expect("set_mode");
    session.pump();
    assert!(
        !session.shell.window_state(window).expect("state").visible,
        "a second borderless request must not re-show a window hidden in between"
    );

    // And neither may the restore: the placement's `showCmd` re-shows what the
    // window was at the first borderless entry.
    session
        .shell
        .set_mode(window, DisplayMode::Windowed)
        .expect("set_mode");
    session.pump();
    assert!(
        !session.shell.window_state(window).expect("state").visible,
        "the windowed restore must not re-show a window hidden while borderless"
    );

    // Put the window back, so the session's `Drop` hides and destroys a window
    // in the state the other mode tests leave theirs.
    session
        .shell
        .set_visible(window, true)
        .expect("set_visible");
    session.pump();
    assert!(
        session.shell.window_state(window).expect("state").visible,
        "showing it again works"
    );
}

/// A borderless request naming a monitor lands on that monitor, and one naming a
/// monitor that is not there is a clean error.
#[test]
#[ignore = "needs a Windows desktop; run tests/run-win32-e2e.ps1"]
fn borderless_on_a_named_monitor_lands_on_that_monitor() {
    let mut session = Session::open();
    let window = session.window("named monitor");
    let hwnd = session.hwnd(window);

    let monitors: Vec<(crcbl_shell::MonitorId, PhysicalRect, String)> = session
        .shell
        .monitors()
        .iter()
        .map(|monitor| (monitor.id, monitor.bounds, monitor.name.clone()))
        .collect();
    // A runner has one display, so this loop runs once — and the assertion that
    // it ran at all is what stops "no monitors" from reading as a pass.
    assert!(
        !monitors.is_empty(),
        "a session with a window station has at least one display"
    );
    for (id, bounds, name) in &monitors {
        session
            .shell
            .set_mode(window, DisplayMode::Borderless { monitor: Some(*id) })
            .expect("set_mode");
        session.pump_until("the borderless configuration", |session| {
            session
                .shell
                .window_state(window)
                .is_ok_and(|state| state.mode_request_honoured())
        });
        let rect = desktop::window_rect(hwnd);
        assert_eq!(
            (rect.left, rect.top, rect.width(), rect.height()),
            (
                bounds.x,
                bounds.y,
                i32::try_from(bounds.width).expect("a monitor fits in an i32"),
                i32::try_from(bounds.height).expect("a monitor fits in an i32"),
            ),
            "borderless on {name} put the window at {rect:?} rather than over {bounds:?}"
        );
        session
            .shell
            .set_mode(window, DisplayMode::Windowed)
            .expect("set_mode");
        session.pump_until("the windowed configuration", |session| {
            session
                .shell
                .window_state(window)
                .is_ok_and(|state| state.effective_mode() == Some(DisplayMode::Windowed))
        });
    }

    let absent = crcbl_shell::MonitorId(9_999);
    assert!(matches!(
        session.shell.set_mode(
            window,
            DisplayMode::Borderless {
                monitor: Some(absent)
            }
        ),
        Err(ShellError::NoSuchMonitor(9_999))
    ));
    assert!(matches!(
        session.shell.create_window(&WindowDesc {
            title: "born on a monitor that is not there",
            mode: DisplayMode::Borderless {
                monitor: Some(absent)
            },
            size: SIZE,
            ..WindowDesc::default()
        }),
        Err(ShellError::NoSuchMonitor(9_999))
    ));
}

/// The enumerated monitors describe the desktop the system describes.
#[test]
#[ignore = "needs a Windows desktop; run tests/run-win32-e2e.ps1"]
fn the_monitors_tile_the_virtual_screen_the_system_reports() {
    let session = Session::open();
    let screen = desktop::virtual_screen();
    let monitors = session.shell.monitors();
    assert!(
        !monitors.is_empty(),
        "a session with a window station has at least one display; the virtual screen is {screen:?}"
    );
    assert_eq!(
        monitors.iter().filter(|monitor| monitor.is_primary).count(),
        1,
        "exactly one primary, so a consumer's default is unambiguous"
    );

    let mut ids: Vec<_> = monitors.iter().map(|monitor| monitor.id).collect();
    let count = ids.len();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), count, "ids are unique within a session");

    for monitor in monitors {
        assert!(!monitor.size().is_empty(), "{}", monitor.name);
        assert!(monitor.scale_factor > 0.0, "{}", monitor.name);
        // Refresh is either the documented zero — "the backend cannot
        // determine it", which is what a virtual output like this runner's
        // desktop honestly reports — or a plausible rate. The unit is
        // millihertz: a value in whole hertz here (59 instead of 59940) would
        // fail this band as loudly as a nonsense rate would.
        assert!(
            monitor.refresh_millihertz == 0
                || (10_000..=1_000_000).contains(&monitor.refresh_millihertz),
            "{}'s refresh {} mHz is not a plausible display rate",
            monitor.name,
            monitor.refresh_millihertz,
        );
        // Every monitor is inside the virtual screen, which is the definition of
        // the virtual screen. Signed on both sides: a display left of the
        // primary has a negative origin, and a test that assumed zero would pass
        // on a one-display runner and fail on a desk.
        let bounds = monitor.bounds;
        let right = bounds.x + i32::try_from(bounds.width).expect("a monitor fits in an i32");
        let bottom = bounds.y + i32::try_from(bounds.height).expect("a monitor fits in an i32");
        assert!(
            bounds.x >= screen.left
                && bounds.y >= screen.top
                && right <= screen.right
                && bottom <= screen.bottom,
            "{} at {bounds:?} is not inside the virtual screen {screen:?}",
            monitor.name
        );
        // The work area is the taskbar's doing and is a *subset*, never a
        // superset — a backend that swapped the two would report a work area
        // larger than the display.
        let work = monitor.work_area;
        assert!(
            work.x >= bounds.x
                && work.y >= bounds.y
                && work.x + i32::try_from(work.width).expect("a work area fits in an i32") <= right
                && work.y + i32::try_from(work.height).expect("a work area fits in an i32")
                    <= bottom,
            "{}'s work area {work:?} is not inside its bounds {bounds:?}",
            monitor.name
        );
        assert_eq!(
            session.shell.monitor(monitor.id).map(|found| &found.name),
            Some(&monitor.name)
        );
    }
    assert_eq!(
        session.shell.monitor(crcbl_shell::MonitorId(9_999)),
        None,
        "a monitor that is not there is None, not a panic"
    );
}

/// Focus follows the foreground window, and exactly one window has it.
///
/// New over the in-crate suite in the way that matters: those tests send
/// `WM_SETFOCUS` and `WM_KILLFOCUS` by hand, because CI cannot click on a
/// window. Here the *system* decides who is in front and the messages arrive
/// through the queue, which is the only version of this that could catch a
/// backend that never handled them.
#[test]
#[ignore = "needs a Windows desktop; run tests/run-win32-e2e.ps1"]
fn focus_follows_the_foreground_window() {
    let mut session = Session::open();
    let first = session.window("focus one");
    let second = session.window("focus two");
    assert_ne!(session.hwnd(first), session.hwnd(second));

    for (front, back) in [(first, second), (second, first)] {
        // Drained *before* the request, not after: creating and showing two
        // windows produces focus changes of its own, and an `any` over events
        // that included them would be satisfied by a `Focus` this iteration did
        // not cause.
        session.events.clear();
        session.foreground(front);
        session.pump_until("the other window to give up the keyboard", |session| {
            session
                .shell
                .window_state(back)
                .is_ok_and(|state| !state.focused)
        });
        assert!(
            session.shell.window_state(front).expect("state").focused,
            "the foreground window has the keyboard; the desktop says it is {:?} and this one \
             is {:?}",
            desktop::foreground_window(),
            session.hwnd(front)
        );
        assert!(
            session
                .events
                .iter()
                .any(|event| matches!(event, ShellEvent::Focus { window, focused: true, .. } if *window == front)),
            "and it was announced rather than only observed: {:?}",
            session.names()
        );
        session.events.clear();
    }
}
