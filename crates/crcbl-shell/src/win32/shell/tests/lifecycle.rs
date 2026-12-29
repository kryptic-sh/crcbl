//! Window lifecycle, capabilities, modes, DPI icons, monitors, and
//! transparency tests.

use std::rc::Rc;

use crcbl_core::SurfaceTarget;

use super::super::super::ffi::{
    self,
    Handle,
    Lparam,
    MinMaxInfo,
    Rect,
    msg,
};
use super::super::super::icon;
use super::super::Win32Shell;
use super::desktop::shell;
use super::harness::{
    hwnd_of,
    menu_against,
    panel_desc,
    styles_and_rect,
    window,
};
use crate::{
    AspectRatio,
    CloseReply,
    CursorIcon,
    DisplayMode,
    LogicalSize,
    MimeType,
    MonitorId,
    PhysicalPoint,
    PhysicalSize,
    PointerMode,
    Shell,
    ShellBackend,
    ShellCaps,
    ShellError,
    ShellEvent,
    SizeConstraints,
    WindowDesc,
    WindowId,
};

#[test]
#[ignore = "opens windows on the real desktop: run-win32-e2e.ps1 runs it"]
fn a_window_has_no_size_until_the_first_pump_and_exactly_one_is_enough() {
    // The P0.4 contract, and the Win32 shape of it: the system knew the
    // size before `create_window` returned, so the wait is one pump — not a
    // round trip, and not an invented delay to look like Wayland.
    let mut shell = shell();
    let window = window(&mut shell);
    assert_eq!(
        shell.window_state(window).expect("live").size(),
        None,
        "a freshly created window has not been configured yet"
    );

    let mut events = Vec::new();
    shell.pump(&mut |event| events.push(event));
    let size = shell
        .window_state(window)
        .expect("live")
        .size()
        .expect("one pump is enough on Win32");
    assert!(!size.is_empty(), "{size}");
    assert!(
        events.iter().any(|event| matches!(
            event,
            ShellEvent::Resized { window: reported, .. } if *reported == window
        )),
        "the size arrives as an event, not only as state: {events:?}"
    );

    // And it is not re-delivered: the `WM_SIZE` that `CreateWindowExW`
    // sent is a restatement of a size already published.
    let mut again = Vec::new();
    shell.pump(&mut |event| again.push(event));
    assert!(
        !again
            .iter()
            .any(|event| matches!(event, ShellEvent::Resized { .. })),
        "{again:?}"
    );
}

#[test]
#[ignore = "opens windows on the real desktop: run-win32-e2e.ps1 runs it"]
fn a_window_opens_flips_to_borderless_and_back_and_is_destroyed() {
    let mut shell = shell();
    let window = window(&mut shell);
    shell.pump(&mut |_| {});
    let windowed = shell
        .window_state(window)
        .expect("live")
        .size()
        .expect("configured");

    let primary = shell
        .monitors()
        .iter()
        .find(|monitor| monitor.is_primary)
        .expect("a desktop session has a primary monitor")
        .id;
    let bounds = shell.monitor(primary).expect("just found it").bounds;

    shell
        .set_mode(
            window,
            DisplayMode::Borderless {
                monitor: Some(primary),
            },
        )
        .expect("borderless on a named monitor is what WINDOW_POSITION claims");
    let mut events = Vec::new();
    shell.pump(&mut |event| events.push(event));
    let state = shell.window_state(window).expect("live");
    assert_eq!(
        state.size(),
        Some(bounds.size()),
        "a borderless window covers its monitor exactly"
    );
    assert!(
        state.mode_request_honoured(),
        "Win32 has no window manager to refuse: {state:?}"
    );
    assert!(
        events
            .iter()
            .any(|event| matches!(event, ShellEvent::Resized { .. })),
        "the mode change is reported as a resize: {events:?}"
    );

    shell
        .set_mode(window, DisplayMode::Windowed)
        .expect("and back");
    shell.pump(&mut |_| {});
    let state = shell.window_state(window).expect("live");
    assert_eq!(
        state.size(),
        Some(windowed),
        "the saved WINDOWPLACEMENT restores the windowed size exactly"
    );
    assert_eq!(state.effective_mode(), Some(DisplayMode::Windowed));
    assert!(state.mode_request_honoured());

    shell.destroy_window(window).expect("destroy");
    let mut destroyed = false;
    shell.pump(&mut |event| {
        destroyed |=
            matches!(event, ShellEvent::WindowDestroyed { window: gone } if gone == window);
    });
    assert!(destroyed, "destruction is reported");
    assert!(matches!(
        shell.window_state(window),
        Err(ShellError::InvalidWindow { .. })
    ));
}

#[test]
#[ignore = "opens windows on the real desktop: run-win32-e2e.ps1 runs it"]
fn a_window_created_borderless_can_still_be_made_windowed() {
    // The case with no saved placement to restore: the window has never
    // had a windowed style, so one is built from the descriptor rather
    // than the recorded mode being changed under a window that is still
    // `WS_POPUP`.
    let mut shell = shell();
    let primary = shell
        .monitors()
        .iter()
        .find(|monitor| monitor.is_primary)
        .expect("a primary monitor")
        .id;
    let bounds = shell.monitor(primary).expect("just found it").bounds;
    let window = shell
        .create_window(&WindowDesc {
            title: "crcbl P5C W1 — borderless from the start",
            mode: DisplayMode::Borderless {
                monitor: Some(primary),
            },
            size: LogicalSize::new(800.0, 600.0),
            ..WindowDesc::default()
        })
        .expect("create borderless");
    shell.pump(&mut |_| {});
    let state = shell.window_state(window).expect("live");
    assert_eq!(state.size(), Some(bounds.size()), "it covers the monitor");
    assert!(state.mode_request_honoured());

    shell
        .set_mode(window, DisplayMode::Windowed)
        .expect("and back to a mode it has never been in");
    shell.pump(&mut |_| {});
    let state = shell.window_state(window).expect("live");
    assert_eq!(state.effective_mode(), Some(DisplayMode::Windowed));
    let size = state.size().expect("configured");
    assert_ne!(size, bounds.size(), "it is no longer the monitor: {size}");
    let scale = shell.window(window).expect("live").scale_factor;
    assert_eq!(
        size,
        LogicalSize::new(800.0, 600.0).to_physical(scale),
        "the descriptor's windowed size is what it becomes"
    );
}

/// The text and keyboard bits split or added 2026-10-17, which need no
/// window to read: the set is a constant apart from raw motion.
#[test]
fn dead_keys_and_the_input_method_are_set_and_a_held_keyboard_is_not() {
    for raw_motion in [false, true] {
        let caps = Win32Shell::latch_caps(raw_motion);
        assert!(caps.contains(ShellCaps::TEXT_COMPOSE), "TranslateMessage");
        assert!(caps.contains(ShellCaps::TEXT_IME), "imm32");
        assert!(
            !caps.contains(ShellCaps::PANEL_EXCLUSIVE_KEYBOARD),
            "nothing takes the foreground back once the user clicks away"
        );
    }
}

/// `set_cursor` loads a stock `user32` cursor for every shape, so the bit
/// added 2026-10-18 is a constant too.
#[test]
fn a_named_cursor_shape_is_applied() {
    for raw_motion in [false, true] {
        assert!(
            Win32Shell::latch_caps(raw_motion).contains(ShellCaps::CURSOR_SHAPE),
            "WM_SETCURSOR answers with the shape's stock cursor"
        );
    }
}

/// `set_input_region` sets a window region, which every Windows has, so the
/// bit is a constant. Whether the pointer then passes through is
/// `win32_e2e`'s to show.
#[test]
fn an_input_region_is_applied() {
    for raw_motion in [false, true] {
        assert!(
            Win32Shell::latch_caps(raw_motion).contains(ShellCaps::INPUT_REGION),
            "SetWindowRgn takes the region"
        );
    }
}

/// `SetThreadExecutionState` is in every Windows, so the bit is a constant.
/// That the thread's state follows the windows asking is `awake`'s tests' to
/// show, and that a destroyed window lets go is
/// `a_destroyed_window_stops_keeping_the_display_on`'s.
#[test]
fn the_display_can_be_kept_on() {
    for raw_motion in [false, true] {
        assert!(
            Win32Shell::latch_caps(raw_motion).contains(ShellCaps::IDLE_INHIBIT),
            "SetThreadExecutionState holds the display"
        );
    }
}

/// `ShellExecuteW` is in every Windows, so the bit is a constant. The call
/// itself opens a browser, so no test here makes it.
#[test]
fn a_url_can_be_opened() {
    for raw_motion in [false, true] {
        assert!(
            Win32Shell::latch_caps(raw_motion).contains(ShellCaps::OPEN_URL),
            "ShellExecuteW opens the browser"
        );
    }
}

/// This thread's `ES_DISPLAY_REQUIRED`, read by setting `ES_CONTINUOUS` and
/// putting back what that replaced.
fn display_required() -> bool {
    // SAFETY: flag words by value; together the two calls leave this thread's
    // execution state where they found it.
    let previous = unsafe { ffi::SetThreadExecutionState(ffi::value::ES_CONTINUOUS) };
    assert_ne!(previous, 0, "SetThreadExecutionState refused");
    // SAFETY: as above.
    assert_ne!(unsafe { ffi::SetThreadExecutionState(previous) }, 0);
    previous & ffi::value::ES_DISPLAY_REQUIRED != 0
}

/// The shell's half of `awake`'s bookkeeping: a destroyed window's request
/// ends with it, and a stale handle is refused. The window is created hidden
/// and never shown.
#[test]
#[ignore = "opens windows on the real desktop: run-win32-e2e.ps1 runs it"]
fn a_destroyed_window_stops_keeping_the_display_on() {
    let mut shell = shell();
    let window = shell
        .create_window(&WindowDesc {
            visible: false,
            ..WindowDesc::default()
        })
        .expect("create hidden");
    assert!(!display_required(), "nothing asked yet");
    shell
        .set_idle_inhibit(window, true)
        .expect("keeping the display on");
    assert!(display_required());
    shell.destroy_window(window).expect("destroy");
    assert!(!display_required(), "the destroyed window let go");
    assert!(matches!(
        shell.set_idle_inhibit(window, true),
        Err(ShellError::InvalidWindow { .. })
    ));
    assert!(!display_required());
}

/// The icon a window shows in `slot`, as `WM_GETICON` answers.
fn icon_of(hwnd: Handle, slot: usize) -> Handle {
    // SAFETY: a live window of this thread; `WM_GETICON` reads nothing of ours.
    unsafe { ffi::SendMessageW(hwnd, msg::GET_ICON, slot, 0) as Handle }
}

/// A window takes the executable's icons at its own DPI, and new ones when
/// that DPI changes; the class's stay underneath. The test binary embeds no
/// icon, so `shell32.dll` mapped as a resource file stands in as the
/// executable's. The window is created hidden and never shown.
#[test]
#[ignore = "opens windows on the real desktop: run-win32-e2e.ps1 runs it"]
fn a_window_takes_the_executable_icon_at_its_dpi() {
    let module = super::super::super::icon::tests::shell32();
    let mut shell = shell();
    // SAFETY: `module` stays mapped until after the shell, the only holder
    // of the source, is dropped.
    shell.icon_source = unsafe { icon::IconSource::of(module) }.map(Rc::new);
    let window = shell
        .create_window(&WindowDesc {
            visible: false,
            ..WindowDesc::default()
        })
        .expect("create hidden");
    let hwnd = hwnd_of(&shell, window);
    let side = |metric, dpi| {
        // SAFETY: an index and a DPI by value.
        let side = unsafe { ffi::GetSystemMetricsForDpi(metric, dpi) };
        Some((side, side))
    };
    let pixel_size = super::super::super::icon::tests::pixel_size;
    let dpi = shell.window(window).expect("live").dpi;
    let big = icon_of(hwnd, ffi::value::ICON_BIG);
    assert_eq!(pixel_size(big), side(ffi::value::SM_CX_ICON, dpi));
    assert_eq!(
        pixel_size(icon_of(hwnd, ffi::value::ICON_SMALL)),
        side(ffi::value::SM_CX_SM_ICON, dpi)
    );

    // A move to a monitor at another scale, as the system reports one: the
    // window's own rectangle as the suggestion, so it stays where it is.
    let new_dpi = if dpi == 192 { 96 } else { 192 };
    let mut rect = Rect::default();
    // SAFETY: a live out-parameter and this test's own window.
    assert_ne!(unsafe { ffi::GetWindowRect(hwnd, &raw mut rect) }, 0);
    // SAFETY: `WM_DPICHANGED`'s `lParam` is the suggested rectangle, live
    // for the synchronous call.
    unsafe {
        ffi::SendMessageW(
            hwnd,
            msg::DPI_CHANGED,
            (new_dpi | new_dpi << 16) as usize,
            (&raw const rect) as Lparam,
        )
    };
    shell.pump(&mut |_| {});
    assert_eq!(shell.window(window).expect("live").dpi, new_dpi);
    let replaced = icon_of(hwnd, ffi::value::ICON_BIG);
    assert_ne!(replaced, big, "a new icon, not the old one stretched");
    assert_eq!(pixel_size(big), None, "the replaced icon was destroyed");
    assert_eq!(pixel_size(replaced), side(ffi::value::SM_CX_ICON, new_dpi));
    assert_eq!(
        pixel_size(icon_of(hwnd, ffi::value::ICON_SMALL)),
        side(ffi::value::SM_CX_SM_ICON, new_dpi)
    );

    shell.destroy_window(window).expect("destroy");
    assert_eq!(pixel_size(replaced), None, "destroyed with the window");
    drop(shell);
    // SAFETY: mapped above, and nothing holds the source now.
    unsafe { ffi::FreeLibrary(module) };
}

/// Nothing in a plain `HWND`'s messages paces presents, so a frame is answered
/// at the next pump and the bit says the compositor is not the one pacing.
#[test]
fn frames_are_not_paced_by_the_compositor() {
    for raw_motion in [false, true] {
        assert!(!Win32Shell::latch_caps(raw_motion).contains(ShellCaps::FRAME_CALLBACK));
    }
}

#[test]
#[ignore = "opens windows on the real desktop: run-win32-e2e.ps1 runs it"]
fn the_capabilities_are_exactly_what_this_backend_implements() {
    let mut shell = shell();
    let window = window(&mut shell);
    let caps = shell.caps();
    for present in [
        ShellCaps::MULTI_WINDOW,
        ShellCaps::EVENT_WAIT,
        ShellCaps::WINDOW_POSITION,
        ShellCaps::SERVER_DECORATIONS,
        ShellCaps::FRACTIONAL_SCALE,
        ShellCaps::ASPECT_HINT_HONORED,
        ShellCaps::POINTER_LOCK,
        ShellCaps::POINTER_CONFINE,
        ShellCaps::POINTER_WARP,
        ShellCaps::CLIPBOARD,
        ShellCaps::DRAG_DROP,
        ShellCaps::TEXT_IME,
        ShellCaps::TEXT_COMPOSE,
        ShellCaps::TOUCH,
        ShellCaps::PANEL,
        ShellCaps::PANEL_RESERVE,
        ShellCaps::POPUP,
        ShellCaps::POPUP_REPOSITION,
        ShellCaps::TRANSPARENT,
        ShellCaps::CURSOR_SHAPE,
        ShellCaps::INPUT_REGION,
        ShellCaps::IDLE_INHIBIT,
        ShellCaps::OPEN_URL,
    ] {
        assert!(caps.contains(present), "{present:?} is implemented");
    }
    // Latched from the registration rather than assumed — the one bit on
    // this backend that is not a constant.
    assert!(
        caps.contains(ShellCaps::RAW_POINTER_MOTION),
        "RegisterRawInputDevices was refused on this runner, which is a finding"
    );
    assert!(caps.has_mouselook(), "both halves, which is the point");

    // Clear, for a stated reason: a plain `HWND` presents at its own size.
    // A capability that overstates itself is worse than one that is missing.
    assert!(!caps.contains(ShellCaps::HW_UPSCALE));
    assert!(!caps.contains(ShellCaps::PANEL_EXCLUSIVE_KEYBOARD));
    assert!(!caps.contains(ShellCaps::FRAME_CALLBACK));
    assert_eq!(caps, shell.caps(), "latched for the shell's lifetime");

    // And the methods agree with the bits, which is what makes them
    // checkable rather than decorative.
    assert!(shell.clipboard_offer(window, &[]).is_ok());
    assert!(shell.clipboard_request(window, MimeType::TextUtf8).is_ok());
    assert!(
        shell.clipboard_readable(window),
        "Win32 has no focus gate, so the trait's default is exactly right"
    );
    for mode in [
        PointerMode::Free,
        PointerMode::Confined,
        PointerMode::Locked,
        PointerMode::Free,
    ] {
        assert!(
            shell.set_pointer_mode(window, mode).is_ok(),
            "{mode:?} is claimed by the capability set"
        );
        assert_eq!(shell.window_state(window).expect("live").pointer_mode, mode);
    }
    assert!(shell.warp_pointer(window, PhysicalPoint::ORIGIN).is_ok());
    assert!(
        shell
            .set_cursor(window, Some(CursorIcon::Crosshair))
            .is_ok()
    );
    assert!(shell.set_cursor(window, None).is_ok());
}

#[test]
#[ignore = "opens windows on the real desktop: run-win32-e2e.ps1 runs it"]
fn a_decorated_window_really_is_decorated() {
    // What `SERVER_DECORATIONS` claims, observed rather than asserted from
    // the style word: a windowed window's outer rectangle is larger than
    // its client area, and a borderless one's is not.
    let mut shell = shell();
    let window = window(&mut shell);
    shell.pump(&mut |_| {});
    let client = shell
        .window_state(window)
        .expect("live")
        .size()
        .expect("configured");
    let frame = Win32Shell::frame_for(
        super::super::super::geometry::styles(DisplayMode::Windowed, true),
        shell.window(window).expect("live").dpi,
    );
    assert!(frame.height > 0, "a caption has a height: {frame:?}");
    assert!(frame.width > 0, "a border has a width: {frame:?}");
    assert!(!client.is_empty());

    let flush = Win32Shell::frame_for(
        super::super::super::geometry::styles(DisplayMode::Borderless { monitor: None }, true),
        shell.window(window).expect("live").dpi,
    );
    assert_eq!(
        flush,
        super::super::super::geometry::Frame::default(),
        "WS_POPUP has no frame at all"
    );
}

#[test]
#[ignore = "opens windows on the real desktop: run-win32-e2e.ps1 runs it"]
fn the_size_constraints_reach_the_window_procedure() {
    // `WM_GETMINMAXINFO` and `WM_SIZING` are otherwise only sent by a user
    // dragging a window edge. Sending them by hand runs the real procedure
    // against the real cached limits, which is the only way to test the
    // aspect lock and the track sizes without a mouse.
    let mut shell = shell();
    let window = window(&mut shell);
    shell
        .set_constraints(
            window,
            SizeConstraints {
                min: Some(LogicalSize::new(640.0, 480.0)),
                max: Some(LogicalSize::new(1920.0, 1080.0)),
                aspect: Some(AspectRatio::WIDESCREEN),
            },
        )
        .expect("constraints are a request every backend accepts");
    let hwnd = hwnd_of(&shell, window);
    let scale = shell.window(window).expect("live").scale_factor;

    let mut info = MinMaxInfo::default();
    // SAFETY: sending a message to this shell's own window on the thread
    // that owns it; `info` is a live, initialised `MINMAXINFO` and
    // `WM_GETMINMAXINFO` is documented to take a pointer to one.
    unsafe {
        ffi::SendMessageW(
            hwnd,
            msg::GET_MIN_MAX_INFO,
            0,
            (&raw mut info) as super::super::super::ffi::Lparam,
        );
    }
    let min_client_width = (640.0 * scale).round() as i32;
    assert!(
        info.pt_min_track_size.x >= min_client_width,
        "the minimum is the client minimum plus the frame: {info:?}"
    );
    assert!(
        info.pt_max_track_size.x >= (1920.0 * scale).round() as i32,
        "{info:?}"
    );

    let mut rect = Rect {
        left: 100,
        top: 100,
        right: 1100,
        bottom: 1100,
    };
    // SAFETY: as above; `WM_SIZING` is documented to take a pointer to the
    // `RECT` the system is about to apply, and rewriting it is how a resize
    // is constrained.
    let handled = unsafe {
        ffi::SendMessageW(
            hwnd,
            msg::SIZING,
            super::super::super::ffi::value::WMSZ_RIGHT,
            (&raw mut rect) as super::super::super::ffi::Lparam,
        )
    };
    assert_eq!(handled, 1, "the rectangle was rewritten");
    assert_eq!(rect.width(), 1000, "the dragged edge never moves");
    assert!(
        rect.height() < 700,
        "16:9 makes a 1000-wide window a little over 560 tall: {rect:?}"
    );
    assert!(rect.height() > 450, "{rect:?}");
}

#[test]
#[ignore = "opens windows on the real desktop: run-win32-e2e.ps1 runs it"]
fn a_close_request_is_intercepted_and_can_be_refused_then_accepted() {
    let mut shell = shell();
    let window = window(&mut shell);
    shell.pump(&mut |_| {});
    assert!(matches!(
        shell.reply_close_request(window, CloseReply::Keep),
        Err(ShellError::NoPendingCloseRequest { .. })
    ));

    let hwnd = hwnd_of(&shell, window);
    // SAFETY: `WM_CLOSE` to this shell's own window — exactly what the
    // title bar's close button sends.
    unsafe { ffi::SendMessageW(hwnd, msg::CLOSE, 0, 0) };
    let mut asked = false;
    shell.pump(&mut |event| {
        asked |= matches!(event, ShellEvent::CloseRequested { window: asked } if asked == window);
    });
    assert!(asked, "WM_CLOSE is a question, not a notification");
    assert!(
        shell
            .window_state(window)
            .expect("still open")
            .close_pending
    );

    shell
        .reply_close_request(window, CloseReply::Keep)
        .expect("refusing is allowed");
    assert!(
        shell.window_state(window).is_ok(),
        "the window survives a refusal — DefWindowProc would have destroyed it"
    );
    assert!(!shell.window_state(window).expect("open").close_pending);

    // SAFETY: as above.
    unsafe { ffi::SendMessageW(hwnd, msg::CLOSE, 0, 0) };
    shell.pump(&mut |_| {});
    shell
        .reply_close_request(window, CloseReply::Close)
        .expect("and accepting closes it");
    assert!(matches!(
        shell.window_state(window),
        Err(ShellError::InvalidWindow { .. })
    ));
}

#[test]
#[ignore = "opens windows on the real desktop: run-win32-e2e.ps1 runs it"]
fn every_method_taking_a_window_rejects_a_stale_handle() {
    // Implementor obligation 1, method by method: a destroyed handle must
    // never act on whatever window took the slot.
    let mut shell = shell();
    let stale = window(&mut shell);
    shell.destroy_window(stale).expect("destroy");

    let invalid = |result: Result<(), ShellError>| {
        assert!(
            matches!(result, Err(ShellError::InvalidWindow { .. })),
            "{result:?}"
        );
    };
    invalid(shell.window_state(stale).map(|_| ()));
    invalid(shell.set_title(stale, "gone"));
    invalid(shell.set_visible(stale, true));
    invalid(shell.set_mode(stale, DisplayMode::Windowed));
    invalid(shell.set_constraints(stale, SizeConstraints::NONE));
    invalid(shell.surface_target(stale).map(|_| ()));
    invalid(shell.set_cursor(stale, None));
    invalid(shell.set_pointer_mode(stale, PointerMode::Free));
    invalid(shell.warp_pointer(stale, PhysicalPoint::ORIGIN));
    invalid(shell.reply_close_request(stale, CloseReply::Keep));
    invalid(shell.clipboard_offer(stale, &[]));
    invalid(
        shell
            .clipboard_request(stale, MimeType::TextUtf8)
            .map(|_| ()),
    );
    invalid(shell.destroy_window(stale));
    assert!(!shell.clipboard_readable(stale));
}

#[test]
#[ignore = "opens windows on the real desktop: run-win32-e2e.ps1 runs it"]
fn two_windows_coexist_and_are_told_apart() {
    // What `MULTI_WINDOW` claims.
    let mut shell = shell();
    let first = window(&mut shell);
    let second = shell
        .create_window(&WindowDesc {
            title: "crcbl P5C W1 — second",
            size: LogicalSize::new(640.0, 480.0),
            ..WindowDesc::default()
        })
        .expect("a second window");
    assert_ne!(first, second);
    assert_ne!(hwnd_of(&shell, first), hwnd_of(&shell, second));

    let mut resized = Vec::new();
    shell.pump(&mut |event| {
        if let ShellEvent::Resized { window, size, .. } = event {
            resized.push((window, size));
        }
    });
    assert_eq!(resized.len(), 2, "one configuration each: {resized:?}");
    let sizes: Vec<PhysicalSize> = resized.iter().map(|(_, size)| *size).collect();
    assert_ne!(sizes[0], sizes[1], "and they are not the same window twice");

    // Destroying one leaves the other alone.
    shell.destroy_window(first).expect("destroy");
    assert!(shell.window_state(second).is_ok());
    assert!(shell.window_state(first).is_err());
}

/// The `System.AppUserModel.ID` on `hwnd`'s property store, read through the
/// `windows` crate rather than this backend's own declarations.
fn app_user_model_id(hwnd: Handle) -> Option<String> {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Storage::EnhancedStorage::PKEY_AppUserModel_ID;
    use windows::Win32::UI::Shell::PropertiesSystem::{
        IPropertyStore,
        SHGetPropertyStoreForWindow,
    };
    // SAFETY: a live window of this thread; the store is released when the
    // `IPropertyStore` drops.
    let store: IPropertyStore =
        unsafe { SHGetPropertyStoreForWindow(HWND(hwnd)) }.expect("a window has a property store");
    // SAFETY: reads one property into a `PROPVARIANT` the crate owns and clears.
    let value = unsafe { store.GetValue(&PKEY_AppUserModel_ID) }.expect("the property reads");
    let text = value.to_string();
    (!text.is_empty()).then_some(text)
}

/// **`app_id` labels the window, and only one Windows accepts.** The ID is
/// the window's own AppUserModelID, read back from its property store; one
/// with a space is left off, and the window is still made.
#[test]
#[ignore = "opens windows on the real desktop: run-win32-e2e.ps1 runs it"]
fn app_id_is_the_windows_own_app_user_model_id() {
    let mut shell = shell();
    let labelled = shell
        .create_window(&WindowDesc {
            title: "app id",
            app_id: "Kryptic.Crcbl.E2E",
            ..WindowDesc::default()
        })
        .expect("a window with an app id");
    let unlabelled = shell
        .create_window(&WindowDesc {
            title: "bad app id",
            app_id: "Kryptic Crcbl",
            ..WindowDesc::default()
        })
        .expect("an app id Windows would refuse does not refuse the window");
    assert_eq!(
        app_user_model_id(hwnd_of(&shell, labelled)).as_deref(),
        Some("Kryptic.Crcbl.E2E")
    );
    assert_eq!(app_user_model_id(hwnd_of(&shell, unlabelled)), None);
    shell.destroy_window(labelled).expect("destroy");
    shell.destroy_window(unlabelled).expect("destroy");
}

#[test]
#[ignore = "opens windows on the real desktop: run-win32-e2e.ps1 runs it"]
fn the_monitors_are_enumerated_with_one_primary_and_a_scale_factor() {
    let shell = shell();
    let monitors = shell.monitors();
    assert!(
        !monitors.is_empty(),
        "a session with a window station has at least one display"
    );
    assert_eq!(
        monitors.iter().filter(|monitor| monitor.is_primary).count(),
        1,
        "exactly one primary: {monitors:?}"
    );
    for monitor in monitors {
        assert!(!monitor.name.is_empty(), "the device name: {monitor:?}");
        assert!(!monitor.size().is_empty(), "{monitor:?}");
        assert!(monitor.scale_factor >= 0.5, "{monitor:?}");
        assert!(
            monitor.work_area.width <= monitor.bounds.width
                && monitor.work_area.height <= monitor.bounds.height,
            "the work area is the bounds minus the taskbar: {monitor:?}"
        );
        assert_eq!(
            shell.monitor(monitor.id).map(|found| &found.name),
            Some(&monitor.name),
            "every id resolves"
        );
    }
    let ids: Vec<MonitorId> = monitors.iter().map(|monitor| monitor.id).collect();
    let mut unique = ids.clone();
    unique.sort_unstable();
    unique.dedup();
    assert_eq!(unique.len(), ids.len(), "ids are not reused: {ids:?}");
    assert_eq!(shell.monitor(MonitorId(u32::MAX)), None);
}

#[test]
#[ignore = "opens windows on the real desktop: run-win32-e2e.ps1 runs it"]
fn hiding_a_window_is_real_and_reversible() {
    let mut shell = shell();
    let window = window(&mut shell);
    shell.pump(&mut |_| {});
    assert!(shell.window_state(window).expect("live").visible);

    shell.set_visible(window, false).expect("hide");
    assert!(
        !shell.window_state(window).expect("live").visible,
        "visibility is read back from the system, not assumed from the request"
    );
    shell.set_visible(window, true).expect("show");
    assert!(shell.window_state(window).expect("live").visible);

    // A window created hidden is hidden, which is the fix for the
    // black-window flash on startup.
    let hidden = shell
        .create_window(&WindowDesc {
            visible: false,
            ..WindowDesc::default()
        })
        .expect("create hidden");
    assert!(!shell.window_state(hidden).expect("live").visible);
}

#[test]
#[ignore = "opens windows on the real desktop: run-win32-e2e.ps1 runs it"]
fn the_title_round_trips_and_a_nul_is_refused() {
    let mut shell = shell();
    let window = window(&mut shell);
    shell
        .set_title(window, "crcbl — 日本語 🎮")
        .expect("UTF-16");
    assert!(matches!(
        shell.set_title(window, "save\0nothing"),
        Err(ShellError::InvalidDescriptor(_))
    ));
    assert!(matches!(
        shell.create_window(&WindowDesc {
            app_id: "sh.kryptic\0crcbl",
            ..WindowDesc::default()
        }),
        Err(ShellError::InvalidDescriptor(_)),
    ));
}

#[test]
#[ignore = "opens windows on the real desktop: run-win32-e2e.ps1 runs it"]
fn the_surface_target_exists_before_the_window_is_configured() {
    // The seam's promise: the *handle* exists as soon as the window does,
    // so a HAL surface can be created immediately and only the swapchain
    // waits for the first `Resized`.
    let mut shell = shell();
    let window = window(&mut shell);
    assert_eq!(shell.window_state(window).expect("live").size(), None);

    let target = shell.surface_target(window).expect("available already");
    let SurfaceTarget::Win32 {
        hinstance,
        hwnd,
        transparent,
    } = target
    else {
        panic!("the Win32 backend produces a Win32 target: {target:?}");
    };
    assert_eq!(hwnd.as_ptr(), hwnd_of(&shell, window));
    assert_eq!(hinstance, shell.instance);
    assert!(!transparent, "an opaque window presents to its HWND");

    // And it does not change across a resize, which is what makes
    // "re-query after a mode change" a complete rule.
    shell.pump(&mut |_| {});
    assert_eq!(shell.surface_target(window).expect("still live"), target);
}

#[test]
#[ignore = "opens windows on the real desktop: run-win32-e2e.ps1 runs it"]
fn the_backend_reports_itself_and_is_reachable_by_name() {
    let shell = shell();
    assert_eq!(shell.backend(), ShellBackend::Win32);
    assert_eq!(ShellBackend::Win32.as_str(), "win32");
    let boxed = crate::open_backend(ShellBackend::Win32).expect("registered on Windows");
    assert_eq!(boxed.backend(), ShellBackend::Win32);
    // And the automatic path finds it, because it is the only backend on
    // this platform. Skipped when the environment has an opinion, since
    // `open` is documented to obey it.
    if std::env::var(crate::BACKEND_ENV_VAR).is_err() {
        let automatic = crate::open().expect("auto-selection has one candidate here");
        assert_eq!(automatic.backend(), ShellBackend::Win32);
    }
}

/// Whether a window was created with no redirection surface, and whether its
/// surface target says it is transparent: the two halves of a transparent
/// window that the shell owns.
fn transparency_of(shell: &Win32Shell, window: WindowId) -> (bool, bool) {
    use super::super::super::ffi::style;
    let (_, ex_style, _) = styles_and_rect(hwnd_of(shell, window));
    let target = shell.surface_target(window).expect("a live window");
    let SurfaceTarget::Win32 { transparent, .. } = target else {
        panic!("the Win32 backend produces a Win32 target: {target:?}");
    };
    (ex_style & style::EX_NO_REDIRECTION_BITMAP != 0, transparent)
}

/// **A transparent window of every role has no redirection surface and says
/// so in its surface target, and an opaque one has a surface and says not.**
///
/// The mirror of the Wayland e2e test that checks the cap and builds a
/// transparent panel, plus what only Win32 has: the extended style a
/// DirectComposition swapchain needs, and a trip through borderless that
/// rewrites the style word and must not drop it.
///
/// Red if `with_transparency` is skipped at any creation site (that role's
/// style lacks the bit), if `set_styles` stops carrying the bit (the toplevel
/// loses it in borderless), or if `surface_target` stops reporting the flag.
/// What DWM then draws is not read back: corners, border and the desktop
/// showing through are verified by nothing automated.
#[test]
#[ignore = "opens windows on the real desktop: run-win32-e2e.ps1 runs it"]
fn a_transparent_window_of_every_role_has_no_redirection_surface() {
    let mut shell = shell();
    assert!(shell.caps().contains(ShellCaps::TRANSPARENT));

    let opaque = window(&mut shell);
    assert_eq!(transparency_of(&shell, opaque), (false, false));

    let toplevel = shell
        .create_window(&WindowDesc {
            title: "crcbl transparent toplevel",
            transparent: true,
            ..WindowDesc::default()
        })
        .expect("a transparent toplevel");
    let panel = shell
        .create_window(&WindowDesc {
            transparent: true,
            ..panel_desc(
                "crcbl transparent launcher",
                LogicalSize::new(400.0, 300.0),
                crate::PanelDesc {
                    layer: crate::PanelLayer::Overlay,
                    keyboard: crate::PanelKeyboard::Exclusive,
                    ..crate::PanelDesc::default()
                },
            )
        })
        .expect("a transparent panel");
    let popup = shell
        .create_window(&WindowDesc {
            title: "crcbl transparent popup",
            size: LogicalSize::new(120.0, 40.0),
            transparent: true,
            role: crate::WindowRole::Popup(menu_against(panel, crate::PopupInput::Pointer)),
            ..WindowDesc::default()
        })
        .expect("a transparent popup");
    shell.pump(&mut |_| {});
    for (what, window) in [("toplevel", toplevel), ("panel", panel), ("popup", popup)] {
        assert_eq!(transparency_of(&shell, window), (true, true), "{what}");
    }

    shell
        .set_mode(toplevel, DisplayMode::Borderless { monitor: None })
        .expect("borderless");
    shell.pump(&mut |_| {});
    assert_eq!(
        transparency_of(&shell, toplevel),
        (true, true),
        "a style rewrite must not drop the redirection bit"
    );
    shell
        .set_mode(toplevel, DisplayMode::Windowed)
        .expect("windowed");
    shell.pump(&mut |_| {});
    assert_eq!(transparency_of(&shell, toplevel), (true, true), "and back");

    for window in [popup, panel, toplevel, opaque] {
        shell.destroy_window(window).expect("destroy");
    }
}
