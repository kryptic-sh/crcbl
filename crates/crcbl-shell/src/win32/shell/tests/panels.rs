//! Panel, appbar work-area reservation, and full-screen notice tests.

use core::time::Duration;
use std::time::Instant;

use super::super::super::ffi::{
    self,
    msg,
};
use super::super::Win32Shell;
use super::desktop::shell;
use super::harness::{
    focus_and_confirm,
    hwnd_of,
    panel_desc,
    styles_and_rect,
};
use crate::{
    DisplayMode,
    LogicalSize,
    PhysicalRect,
    PhysicalSize,
    Shell,
    ShellEvent,
    WindowDesc,
    WindowId,
};

#[test]
#[ignore = "opens windows on the real desktop: run-win32-e2e.ps1 runs it"]
fn a_bar_is_a_topmost_tool_window_across_the_top_of_its_monitors_work_area() {
    use super::super::super::ffi::style;
    const HEIGHT: f64 = 30.0;
    let mut shell = shell();
    let primary = shell
        .monitors()
        .iter()
        .find(|monitor| monitor.is_primary)
        .cloned()
        .expect("a primary monitor");
    let bar = shell
        .create_window(&panel_desc(
            "crcbl panel bar",
            LogicalSize::new(0.0, HEIGHT),
            crate::PanelDesc {
                monitor: Some(primary.id),
                anchor: crate::PanelAnchor::TOP
                    | crate::PanelAnchor::LEFT
                    | crate::PanelAnchor::RIGHT,
                ..crate::PanelDesc::default()
            },
        ))
        .expect("a panel");
    shell.pump(&mut |_| {});
    let hwnd = hwnd_of(&shell, bar);
    let (window_style, ex_style, rect) = styles_and_rect(hwnd);
    assert_ne!(ex_style & style::EX_TOOL_WINDOW, 0, "out of the taskbar");
    assert_eq!(ex_style & style::EX_APP_WINDOW, 0);
    assert_ne!(ex_style & style::EX_TOPMOST, 0, "above application windows");
    assert_ne!(
        ex_style & style::EX_NO_ACTIVATE,
        0,
        "a bar takes no keyboard"
    );
    assert_ne!(window_style & style::POPUP, 0);
    assert_eq!(window_style & style::CAPTION, 0, "no title bar");

    let height = LogicalSize::new(0.0, HEIGHT)
        .to_physical(primary.scale_factor)
        .height;
    let area = primary.work_area;
    assert_eq!(
        shell.window_state(bar).expect("live").size(),
        Some(PhysicalSize::new(area.width, height)),
        "stretched across the work area, at its own height"
    );
    assert_eq!(
        (rect.left, rect.top, rect.right - rect.left),
        (area.x, area.y, area.width as i32),
        "held against the top of the work area"
    );
    let state = shell.window_state(bar).expect("live");
    assert_eq!(state.effective_mode(), Some(DisplayMode::Windowed));

    // A full-screen request on a panel stays a request.
    shell
        .set_mode(bar, DisplayMode::Borderless { monitor: None })
        .expect("recorded");
    shell.pump(&mut |_| {});
    let state = shell.window_state(bar).expect("live");
    assert_eq!(state.effective_mode(), Some(DisplayMode::Windowed));
    assert!(!state.mode_request_honoured());
    let (_, ex_style, _) = styles_and_rect(hwnd);
    assert_ne!(ex_style & style::EX_TOOL_WINDOW, 0, "still a panel");
    shell.destroy_window(bar).expect("destroy");
}

#[test]
#[ignore = "opens windows on the real desktop: run-win32-e2e.ps1 runs it"]
fn a_launcher_is_centred_on_the_monitor_it_opens_on_and_can_take_the_keyboard() {
    use super::super::super::ffi::style;
    let mut shell = shell();
    let launcher = shell
        .create_window(&panel_desc(
            "crcbl panel launcher",
            LogicalSize::new(400.0, 300.0),
            crate::PanelDesc {
                layer: crate::PanelLayer::Overlay,
                keyboard: crate::PanelKeyboard::Exclusive,
                ..crate::PanelDesc::default()
            },
        ))
        .expect("a panel");
    shell.pump(&mut |_| {});
    let hwnd = hwnd_of(&shell, launcher);
    let (_, ex_style, rect) = styles_and_rect(hwnd);
    assert_eq!(
        ex_style & style::EX_NO_ACTIVATE,
        0,
        "a panel that takes the keyboard can be activated"
    );
    assert_ne!(ex_style & style::EX_TOPMOST, 0);

    let on = shell.monitor_of(hwnd).expect("on a monitor");
    let monitor = shell.monitor(on).cloned().expect("a known monitor");
    let size = LogicalSize::new(400.0, 300.0).to_physical(monitor.scale_factor);
    assert_eq!(
        shell.window_state(launcher).expect("live").size(),
        Some(size),
        "an unanchored panel is the size it asked for"
    );
    let area = monitor.work_area;
    assert_eq!(
        (rect.left, rect.top),
        (
            area.x + (area.width as i32 - size.width as i32) / 2,
            area.y + (area.height as i32 - size.height as i32) / 2,
        ),
        "centred in the work area"
    );
    shell.destroy_window(launcher).expect("destroy");
}

#[test]
#[ignore = "opens windows on the real desktop: run-win32-e2e.ps1 runs it"]
fn a_bottom_layer_panel_is_not_topmost() {
    use super::super::super::ffi::style;
    let mut shell = shell();
    let widget = shell
        .create_window(&panel_desc(
            "crcbl panel widget",
            LogicalSize::new(200.0, 200.0),
            crate::PanelDesc {
                layer: crate::PanelLayer::Bottom,
                anchor: crate::PanelAnchor::TOP | crate::PanelAnchor::RIGHT,
                ..crate::PanelDesc::default()
            },
        ))
        .expect("a panel");
    shell.pump(&mut |_| {});
    let (_, ex_style, _) = styles_and_rect(hwnd_of(&shell, widget));
    assert_eq!(ex_style & style::EX_TOPMOST, 0);
    assert_ne!(ex_style & style::EX_TOOL_WINDOW, 0);
    shell.destroy_window(widget).expect("destroy");
}

/// The primary monitor's work area, asked for again rather than read from the
/// shell's cached list, until `settled` holds or a few seconds pass.
fn work_area_until(shell: &mut Win32Shell, settled: impl Fn(PhysicalRect) -> bool) -> PhysicalRect {
    let deadline = Instant::now() + std::time::Duration::from_secs(5);
    loop {
        let area = shell
            .enumerate_monitors()
            .into_iter()
            .find(|monitor| monitor.is_primary)
            .expect("a primary monitor")
            .work_area;
        if settled(area) || Instant::now() >= deadline {
            return area;
        }
        shell.pump(&mut |_| {});
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

#[test]
#[ignore = "reserves part of the real desktop's work area: run-win32-e2e.ps1 runs it"]
fn a_reserving_bar_is_an_appbar_that_takes_its_edge_and_gives_it_back() {
    const HEIGHT: f64 = 30.0;
    let mut shell = shell();
    let primary = shell
        .monitors()
        .iter()
        .find(|monitor| monitor.is_primary)
        .cloned()
        .expect("a primary monitor");
    let before = work_area_until(&mut shell, |_| true);
    let depth = LogicalSize::new(0.0, HEIGHT)
        .to_physical(primary.scale_factor)
        .height;
    let bar = shell
        .create_window(&panel_desc(
            "crcbl appbar",
            LogicalSize::new(0.0, HEIGHT),
            crate::PanelDesc {
                monitor: Some(primary.id),
                anchor: crate::PanelAnchor::TOP
                    | crate::PanelAnchor::LEFT
                    | crate::PanelAnchor::RIGHT,
                reserve: crate::Reserve::OwnExtent,
                ..crate::PanelDesc::default()
            },
        ))
        .expect("a reserving panel");
    shell.pump(&mut |_| {});
    let reserved = work_area_until(&mut shell, |area| area.y != before.y);
    assert_eq!(
        (reserved.y, reserved.height),
        (before.y + depth as i32, before.height - depth),
        "the work area gave up the bar's height at the top"
    );
    let (_, _, rect) = styles_and_rect(hwnd_of(&shell, bar));
    assert_eq!(
        (rect.top, rect.bottom - rect.top),
        (before.y, depth as i32),
        "the bar sits in the strip it reserved"
    );

    shell.destroy_window(bar).expect("destroy");
    let after = work_area_until(&mut shell, |area| area == before);
    assert_eq!(after, before, "destroying the bar gave the edge back");
}

/// lyr's bar on reload: a reserving bar made taller in place reserves the
/// new height, moves into the new strip and reports the new size as a
/// resize; made to reserve nothing, it gives the edge back while it lives.
#[test]
#[ignore = "reserves part of the real desktop's work area: run-win32-e2e.ps1 runs it"]
fn a_reconfigured_appbar_reserves_its_new_height_and_gives_it_back_when_told() {
    const HEIGHT: f64 = 30.0;
    const TALLER: f64 = 50.0;
    let mut shell = shell();
    let primary = shell
        .monitors()
        .iter()
        .find(|monitor| monitor.is_primary)
        .cloned()
        .expect("a primary monitor");
    let before = work_area_until(&mut shell, |_| true);
    let depth = |height: f64| {
        LogicalSize::new(0.0, height)
            .to_physical(primary.scale_factor)
            .height
    };
    let desc = crate::PanelDesc {
        monitor: Some(primary.id),
        anchor: crate::PanelAnchor::TOP | crate::PanelAnchor::LEFT | crate::PanelAnchor::RIGHT,
        reserve: crate::Reserve::OwnExtent,
        ..crate::PanelDesc::default()
    };
    let bar = shell
        .create_window(&panel_desc(
            "crcbl reconfigured appbar",
            LogicalSize::new(0.0, HEIGHT),
            desc,
        ))
        .expect("a reserving panel");
    shell.pump(&mut |_| {});
    work_area_until(&mut shell, |area| area.y == before.y + depth(HEIGHT) as i32);

    shell
        .set_panel(bar, LogicalSize::new(0.0, TALLER), &desc)
        .expect("set_panel");
    let reserved = work_area_until(&mut shell, |area| area.y == before.y + depth(TALLER) as i32);
    assert_eq!(
        (reserved.y, reserved.height),
        (
            before.y + depth(TALLER) as i32,
            before.height - depth(TALLER)
        ),
        "the work area gave up the new height at the top"
    );
    let (_, _, rect) = styles_and_rect(hwnd_of(&shell, bar));
    assert_eq!(
        (rect.top, rect.bottom - rect.top),
        (before.y, depth(TALLER) as i32),
        "the bar sits in the new strip"
    );
    // `work_area_until` returns without pumping when the work area has
    // already moved, which `ABM_SETPOS` does before it returns, so the
    // `WM_SIZE` the move produced is still waiting to be published.
    let mut resized = Vec::new();
    shell.pump(&mut |event| {
        if let ShellEvent::Resized { window, size, .. } = event
            && window == bar
        {
            resized.push(size.height);
        }
    });
    assert_eq!(
        resized.last(),
        Some(&depth(TALLER)),
        "the new height arrived as a resize"
    );
    assert_eq!(
        shell
            .window_state(bar)
            .expect("live")
            .size()
            .map(|size| size.height),
        Some(depth(TALLER))
    );

    let unreserved = crate::PanelDesc {
        reserve: crate::Reserve::None,
        ..desc
    };
    shell
        .set_panel(bar, LogicalSize::new(0.0, TALLER), &unreserved)
        .expect("set_panel");
    let after = work_area_until(&mut shell, |area| area == before);
    assert_eq!(
        after, before,
        "a bar that stops reserving gives the edge back"
    );
    shell.destroy_window(bar).expect("destroy");
}

/// A reconfigured panel takes the styles of its new layer and keyboard: out
/// of the topmost band for `Bottom`, activatable for `OnDemand`, and back.
#[test]
#[ignore = "opens windows on the real desktop: run-win32-e2e.ps1 runs it"]
fn a_reconfigured_panel_changes_band_and_keyboard_in_place() {
    use super::super::super::ffi::style;
    let mut shell = shell();
    let size = LogicalSize::new(200.0, 200.0);
    let desc = crate::PanelDesc {
        anchor: crate::PanelAnchor::TOP | crate::PanelAnchor::RIGHT,
        ..crate::PanelDesc::default()
    };
    let widget = shell
        .create_window(&panel_desc("crcbl reconfigured panel", size, desc))
        .expect("a panel");
    shell.pump(&mut |_| {});
    let hwnd = hwnd_of(&shell, widget);
    let (_, ex_style, _) = styles_and_rect(hwnd);
    assert_ne!(ex_style & style::EX_TOPMOST, 0);
    assert_ne!(ex_style & style::EX_NO_ACTIVATE, 0);

    let lowered = crate::PanelDesc {
        layer: crate::PanelLayer::Bottom,
        keyboard: crate::PanelKeyboard::OnDemand,
        ..desc
    };
    shell.set_panel(widget, size, &lowered).expect("set_panel");
    shell.pump(&mut |_| {});
    let (_, ex_style, _) = styles_and_rect(hwnd);
    assert_eq!(ex_style & style::EX_TOPMOST, 0, "left the topmost band");
    assert_eq!(ex_style & style::EX_NO_ACTIVATE, 0, "can take the keyboard");
    assert_ne!(ex_style & style::EX_TOOL_WINDOW, 0, "still a panel");

    shell.set_panel(widget, size, &desc).expect("set_panel");
    shell.pump(&mut |_| {});
    let (_, ex_style, _) = styles_and_rect(hwnd);
    assert_ne!(ex_style & style::EX_TOPMOST, 0, "back in the topmost band");
    assert_ne!(ex_style & style::EX_NO_ACTIVATE, 0);
    shell.destroy_window(widget).expect("destroy");
}

/// Explorer notices a full-screen window on its own schedule, after the
/// window takes the foreground; this is a generous ceiling, not a wait.
const FULL_SCREEN_PATIENCE: Duration = Duration::from_secs(10);

/// `QUNS_BUSY`: Explorer believes a full-screen application has the
/// foreground.
const QUNS_BUSY: i32 = 2;

/// `QUNS_RUNNING_D3D_FULL_SCREEN`: the same, for an exclusive Direct3D one.
const QUNS_RUNNING_D3D_FULL_SCREEN: i32 = 3;

/// `QUNS_QUIET_TIME`: the quiet period after a profile's first sign-in, in
/// which Explorer's full-screen detection does not run (see the test).
const QUNS_QUIET_TIME: i32 = 6;

/// What Explorer says of the user's state, from
/// `SHQueryUserNotificationState`, or `None` if it will not say.
fn notification_state() -> Option<i32> {
    #[link(name = "shell32")]
    unsafe extern "system" {
        fn SHQueryUserNotificationState(state: *mut i32) -> i32;
    }
    let mut state = 0;
    // SAFETY: a live out-pointer, which the call fills with one
    // `QUERY_USER_NOTIFICATION_STATE`; zero is `S_OK`.
    (unsafe { SHQueryUserNotificationState(&raw mut state) } == 0).then_some(state)
}

/// Waits until Explorer no longer believes a full-screen application is up,
/// or panics saying it still does. An appbar is told only of a **change**:
/// one left over from an earlier window would swallow the notice a test
/// waits for.
fn wait_for_no_full_screen_app() {
    let deadline = Instant::now() + FULL_SCREEN_PATIENCE;
    let mut state = notification_state();
    while matches!(state, Some(QUNS_BUSY | QUNS_RUNNING_D3D_FULL_SCREEN)) {
        assert!(
            Instant::now() < deadline,
            "Explorer still believes a full-screen application is up (state {state:?})"
        );
        std::thread::sleep(Duration::from_millis(20));
        state = notification_state();
    }
}

/// Pumps until `shell` raises `FullScreenApp` for `bar` with `active`, or
/// panics naming what did arrive and what Explorer believes.
fn wait_for_full_screen_app(shell: &mut Win32Shell, bar: WindowId, active: bool) {
    const PATIENCE: Duration = FULL_SCREEN_PATIENCE;
    let deadline = Instant::now() + PATIENCE;
    let mut seen = Vec::new();
    while Instant::now() < deadline {
        let mut found = false;
        shell.pump(&mut |event| {
            if let ShellEvent::FullScreenApp {
                window,
                active: now,
            } = event
            {
                seen.push((window, now));
                found |= window == bar && now == active;
            }
        });
        if found {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!(
        "no FullScreenApp {{ active: {active} }} for the bar; saw {seen:?}; Explorer's \
         notification state is {:?}",
        notification_state()
    );
}

#[test]
#[ignore = "reserves part of the real desktop's work area: run-win32-e2e.ps1 runs it"]
fn a_reserving_bar_is_told_when_a_full_screen_window_opens_and_closes() {
    let mut shell = shell();
    let primary = shell
        .monitors()
        .iter()
        .find(|monitor| monitor.is_primary)
        .cloned()
        .expect("a primary monitor");
    let before = work_area_until(&mut shell, |_| true);
    let bar = shell
        .create_window(&panel_desc(
            "crcbl full-screen appbar",
            LogicalSize::new(0.0, 30.0),
            crate::PanelDesc {
                monitor: Some(primary.id),
                anchor: crate::PanelAnchor::TOP
                    | crate::PanelAnchor::LEFT
                    | crate::PanelAnchor::RIGHT,
                reserve: crate::Reserve::OwnExtent,
                ..crate::PanelDesc::default()
            },
        ))
        .expect("a reserving panel");
    work_area_until(&mut shell, |area| area.y != before.y);
    wait_for_no_full_screen_app();

    let game = shell
        .create_window(&WindowDesc {
            title: "crcbl full-screen game",
            mode: DisplayMode::Borderless {
                monitor: Some(primary.id),
            },
            ..WindowDesc::default()
        })
        .expect("a borderless window over the monitor");
    let game_hwnd = hwnd_of(&shell, game);
    focus_and_confirm(&mut shell, game, game_hwnd);
    if notification_state() == Some(QUNS_QUIET_TIME) {
        // Every failure of this test on CI's runners came with Explorer in its
        // quiet period, still reporting it with the full-screen window up: in
        // that state Explorer does not detect full-screen windows, so no
        // appbar is told. The notification is then delivered as Explorer
        // delivers it, to the bar's callback message, so the shell's half —
        // turning it into `FullScreenApp` — is still what is checked; only
        // Explorer's detection goes unexercised on such a runner, and the log
        // says so.
        eprintln!(
            "Explorer is in its quiet period and detects no full-screen window; \
             delivering ABN_FULLSCREENAPP to the bar directly"
        );
        let bar_hwnd = hwnd_of(&shell, bar);
        for (open, l_param) in [(true, 1), (false, 0)] {
            // SAFETY: the appbar callback message to this shell's own window,
            // with `ABN_FULLSCREENAPP` and the open flag Explorer sends.
            unsafe {
                ffi::SendMessageW(
                    bar_hwnd,
                    msg::APP_BAR,
                    ffi::appbar::FULL_SCREEN_APP as usize,
                    l_param,
                );
            }
            wait_for_full_screen_app(&mut shell, bar, open);
        }
        shell.destroy_window(game).expect("destroy the game");
    } else {
        wait_for_full_screen_app(&mut shell, bar, true);
        shell.destroy_window(game).expect("destroy the game");
        wait_for_full_screen_app(&mut shell, bar, false);
    }

    shell.destroy_window(bar).expect("destroy the bar");
    assert_eq!(
        work_area_until(&mut shell, |area| area == before),
        before,
        "the edge is given back"
    );
}
