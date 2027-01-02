//! Window lifecycle, modes, monitors, scale and frame requests.

use std::time::{
    Duration,
    Instant,
};

use crcbl_shell::wayland_test_support::GlobalHotplug;
use crcbl_shell::{
    CloseReply,
    DisplayMode,
    LogicalSize,
    ShellCaps,
    ShellError,
    ShellEvent,
    SizeConstraints,
    SurfaceTarget,
    WindowDesc,
    WindowId,
};

use super::harness::{
    APP_ID,
    OUTPUT_NAME,
    OUTPUT_SIZE,
    OutputScale,
    SECOND_OUTPUT_NAME,
    SECOND_OUTPUT_SIZE,
    SECOND_OUTPUT_X,
    Session,
    WAIT,
    desc,
    wm_close,
    wm_focus_first_output,
    wm_fullscreen,
    wm_manages,
    wm_output_power,
    wm_output_scale,
    wm_resize,
};

/// The headline assertion of the slice: a real compositor confirms the
/// unconfigured-window model P0.4 was designed around.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn a_window_is_unconfigured_until_the_compositor_says_otherwise() {
    let mut session = Session::open();
    let window = session.create(&desc("crcbl e2e", LogicalSize::new(960.0, 540.0)));

    // Immediately after `create_window` there is no size, so there is nothing to
    // build a swapchain from. This is the whole reason `WindowState::size`
    // returns an `Option`.
    let state = session.shell.window_state(window).expect("live window");
    assert!(
        !state.is_configured(),
        "an xdg_surface has no size until the compositor answers"
    );
    assert_eq!(state.size(), None);
    assert_eq!(state.scale_factor(), None);
    assert_eq!(state.effective_mode(), None);
    assert!(!state.mode_request_honoured());

    session.pump_until("the first configure", |session| {
        session.size(window).is_some()
    });

    let state = session.shell.window_state(window).expect("live window");
    let size = state.size().expect("configured");
    assert!(
        !size.is_empty(),
        "a configured window has a real extent, not 0x0: {size:?}"
    );
    let scale = state.scale_factor().expect("configured");
    assert!(scale > 0.0, "scale factor must be positive, got {scale}");
    assert_eq!(
        state.effective_mode(),
        Some(DisplayMode::Windowed),
        "no fullscreen was requested"
    );
    assert!(state.mode_request_honoured());

    // The event stream said the same thing the snapshot does — a consumer that
    // handles `Resized` and one that polls `window_state` must agree.
    let resized = session
        .events
        .iter()
        .rev()
        .find_map(|event| match event {
            ShellEvent::Resized {
                window: which,
                size,
                scale_factor,
            } if *which == window => Some((*size, *scale_factor)),
            _ => None,
        })
        .expect("a Resized carried the first configure");
    assert_eq!(resized, (size, scale));

    session.shell.destroy_window(window).expect("destroy");
}

/// The compositor's first configure typically dictates **no** size at all —
/// the single biggest difference from what `HeadlessShell` models.
/// A compositor that dies takes every window with it, and the program hears it.
///
/// Before, the shell logged the loss and said nothing more: the engine waited
/// on a connection that answered at once, and a sandbox whose sway was killed
/// ran on at 80% of a core with no window, for hours, until something killed
/// it too. `WindowDestroyed` is what the seam says when a window goes without
/// being asked, so a lost connection says it once per window — the mapped one
/// and the one never mapped — and both handles go stale.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn a_lost_connection_reports_every_window_destroyed() {
    let mut session = Session::open();
    let mapped = session.create_mapped(&desc(
        "crcbl e2e lost mapped",
        LogicalSize::new(320.0, 200.0),
    ));
    let unmapped = session.create(&desc(
        "crcbl e2e lost unmapped",
        LogicalSize::new(320.0, 200.0),
    ));
    session.pump();
    session.events.clear();

    crcbl_shell::wayland_test_support::sever(&*session.shell, mapped).expect("sever");
    let destroyed = |session: &Session, window: WindowId| {
        session
            .events
            .contains(&ShellEvent::WindowDestroyed { window })
    };
    session.pump_until("every window reported destroyed", |session| {
        destroyed(session, mapped) && destroyed(session, unmapped)
    });
    for window in [mapped, unmapped] {
        assert!(
            matches!(
                session.shell.window_state(window),
                Err(ShellError::InvalidWindow { .. })
            ),
            "a window the connection took is a stale handle"
        );
    }
}

#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn the_first_configure_falls_back_to_the_requested_size() {
    let mut session = Session::open();
    let requested = LogicalSize::new(800.0, 600.0);
    let window = session.create(&desc("crcbl e2e first configure", requested));
    session.pump_until("the first configure", |session| {
        session.size(window).is_some()
    });

    // sway answers the initial commit of an unmapped floating toplevel with
    // `0 x 0`, which xdg-shell defines as "you choose". `HeadlessShell` always
    // dictates a size, so a consumer written only against it never exercises
    // this path — and a backend that forwarded the zero would report an empty
    // window forever.
    let state = session.shell.window_state(window).expect("live window");
    let scale = state.scale_factor().expect("configured");
    assert_eq!(
        state.size(),
        Some(requested.to_physical(scale)),
        "with no compositor-chosen size, the request stands"
    );
    session.shell.destroy_window(window).expect("destroy");
}

/// The finding this slice exists to report, written as an assertion.
///
/// An `xdg_toplevel` with no buffer is *configured* but not *managed*: the
/// compositor has answered the handshake, and that is all it will ever do until
/// something attaches a buffer. `HeadlessShell` models no such state — its
/// windows are fully live from the first configure — and every consumer written
/// against it will therefore assume a compositor-chosen size arrives on its own.
/// It does not.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn an_unmapped_window_is_configured_but_not_yet_managed() {
    let mut session = Session::open();
    let window = session.create(&desc("crcbl e2e unmapped", LogicalSize::new(700.0, 500.0)));
    session.pump_until("the first configure", |session| {
        session.size(window).is_some()
    });

    // Not in the window manager's tree at all: a criteria command matches
    // nothing, which is why the resize and close tests below have to map first.
    assert!(
        !wm_manages(APP_ID),
        "an unmapped toplevel must not be addressable by window-manager criteria"
    );

    // And asking for fullscreen changes nothing, because there is nothing to
    // place. A test that expected a configure here would hang for its whole
    // timeout — which is exactly what the first draft of this suite did.
    session
        .shell
        .set_mode(window, DisplayMode::Borderless { monitor: None })
        .expect("set_mode");
    let settled = Instant::now() + Duration::from_millis(400);
    while Instant::now() < settled {
        session.pump();
        session.shell.wait_events(Some(Duration::from_millis(20)));
    }
    assert_eq!(
        session
            .shell
            .window_state(window)
            .expect("live")
            .effective_mode(),
        Some(DisplayMode::Windowed),
        "an unmapped surface gets no fullscreen configure"
    );

    // Attaching a buffer is the whole difference. Afterwards the request that
    // was ignored is honoured, and the window is addressable.
    session.map(window);
    session.pump_until(
        "the fullscreen configure a mapped surface gets",
        |session| {
            session
                .shell
                .window_state(window)
                .expect("live")
                .effective_mode()
                .is_some_and(DisplayMode::is_borderless)
        },
    );
    assert_eq!(session.size(window), Some(OUTPUT_SIZE));
    assert!(wm_manages(APP_ID), "a mapped toplevel is in the tree");

    session.shell.destroy_window(window).expect("destroy");
}

/// The one platform leak, populated before the size is known.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn the_surface_target_exists_before_the_window_has_a_size() {
    let mut session = Session::open();
    let window = session.create(&desc("crcbl e2e surface", LogicalSize::new(640.0, 480.0)));

    // `Shell::surface_target` promises the *handle* is available at creation
    // and only the extent waits. That is the split P1's `crcbl-vk` depends on:
    // `vkCreateWaylandSurfaceKHR` can run now, the swapchain cannot.
    let target = session.shell.surface_target(window).expect("live window");
    let SurfaceTarget::Wayland {
        display,
        surface,
        transparent,
        main_device: _,
    } = target
    else {
        panic!("a Wayland backend must produce a Wayland target, got {target:?}");
    };
    assert_eq!(target.platform_name(), "wayland");
    assert!(target.is_windowed());
    assert!(!transparent, "the window was not asked to be transparent");
    let (display_before, surface_before) = (display, surface);

    session.pump_until("the first configure", |session| {
        session.size(window).is_some()
    });

    // Stable across the configure: the compositor resizing a surface does not
    // replace it, so a HAL surface built at creation stays valid.
    let SurfaceTarget::Wayland {
        display, surface, ..
    } = session.shell.surface_target(window).expect("live window")
    else {
        panic!("the target changed platform");
    };
    assert_eq!(display, display_before, "the wl_display is the connection");
    assert_eq!(surface, surface_before, "the wl_surface outlives a resize");

    session.shell.destroy_window(window).expect("destroy");
    assert!(
        session.shell.surface_target(window).is_err(),
        "a destroyed window's target is gone, not stale"
    );
}

/// Borderless really is a different size, and the compositor says so.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn switching_to_borderless_and_back_reconfigures_the_window() {
    let mut session = Session::open();
    let windowed = LogicalSize::new(640.0, 360.0);
    let window = session.create_mapped(&desc("crcbl e2e mode", windowed));
    let scale = session
        .shell
        .window_state(window)
        .expect("live")
        .scale_factor()
        .expect("configured");
    let before = session.size(window).expect("configured");
    session.take_names();

    session
        .shell
        .set_mode(window, DisplayMode::Borderless { monitor: None })
        .expect("set_mode");
    // A request, not a command: nothing about the effective state changed yet.
    let state = session.shell.window_state(window).expect("live");
    assert_eq!(
        state.requested_mode,
        DisplayMode::Borderless { monitor: None }
    );
    assert_eq!(state.effective_mode(), Some(DisplayMode::Windowed));
    assert!(!state.mode_request_honoured(), "the answer has not arrived");

    session.pump_until("the fullscreen configure", |session| {
        session
            .shell
            .window_state(window)
            .expect("live")
            .effective_mode()
            .is_some_and(DisplayMode::is_borderless)
    });
    let state = session.shell.window_state(window).expect("live");
    assert!(state.mode_request_honoured());
    assert_eq!(
        state.size(),
        Some(OUTPUT_SIZE),
        "borderless covers the whole output declared in the sway config"
    );
    assert!(
        session.names().contains(&"Resized"),
        "the mode change arrived as a Resized: {:?}",
        session.names()
    );
    session.take_names();

    session
        .shell
        .set_mode(window, DisplayMode::Windowed)
        .expect("set_mode");
    session.pump_until("the windowed configure", |session| {
        session
            .shell
            .window_state(window)
            .expect("live")
            .effective_mode()
            == Some(DisplayMode::Windowed)
    });
    assert_eq!(
        session.size(window),
        Some(before),
        "leaving borderless restores the pre-fullscreen geometry"
    );
    let _ = (windowed, scale);

    session.shell.destroy_window(window).expect("destroy");
}

/// [`WindowDesc::mode`] is honoured at creation, with no `set_mode` call
/// anywhere.
///
/// The X11 suite covers the same field; Wayland did not, and this is the path a
/// game's `--fullscreen` flag takes.
///
/// # Which configures the flash claim is about
///
/// `WindowDesc::mode`'s doc says setting it at creation "avoids a visible flash
/// of a decorated window". On Wayland that can only ever be a claim about
/// configures **after the surface is mapped**: xdg-shell requires an initial
/// commit with no buffer, the compositor answers that one with `0x0` — "you
/// choose" — and the backend reports the requested size for it. Nothing is on
/// screen for any of that, because nothing has been painted yet. So this walks
/// the configures one at a time rather than going through
/// [`Session::create_mapped`], and asserts the part a user could actually see:
/// once mapped, no configure reports the windowed size.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn a_window_created_borderless_is_never_mapped_at_its_windowed_size() {
    let mut session = Session::open();
    // Deliberately not the output size, so "it came up borderless" and "it came
    // up at the size we asked for" cannot be the same observation.
    let windowed = LogicalSize::new(640.0, 360.0);
    let window = session.create(&WindowDesc {
        mode: DisplayMode::Borderless { monitor: None },
        ..desc("crcbl e2e born borderless", windowed)
    });
    assert_eq!(
        session
            .shell
            .window_state(window)
            .expect("live")
            .requested_mode,
        DisplayMode::Borderless { monitor: None },
        "the desc's mode is what was asked for",
    );

    session.pump_until("the first configure", |session| {
        session.size(window).is_some()
    });
    let scale = session
        .shell
        .window_state(window)
        .expect("live")
        .scale_factor()
        .expect("configured");

    // Everything after this is a configure about a surface with a buffer on it,
    // which is to say one somebody could see.
    session.take_names();
    session.map(window);
    session.pump_until("the fullscreen configure", |session| {
        session
            .shell
            .window_state(window)
            .expect("live")
            .effective_mode()
            .is_some_and(DisplayMode::is_borderless)
    });

    // The headline, and asserted first: the flash this field exists to prevent
    // is a `Resized` carrying the size the window would have had if it had been
    // created windowed and switched afterwards.
    let flash = windowed.to_physical(scale);
    for event in &session.events {
        if let ShellEvent::Resized { size, .. } = event {
            assert_ne!(
                *size,
                flash,
                "a mapped window was configured at its windowed size, which is \
                 the flash WindowDesc::mode exists to avoid: {:?}",
                session.names()
            );
        }
    }

    let state = session.shell.window_state(window).expect("live");
    assert!(state.mode_request_honoured());
    assert_eq!(
        state.size(),
        Some(OUTPUT_SIZE),
        "borderless covers the whole output declared in the sway config",
    );

    session.shell.destroy_window(window).expect("destroy");
}

/// A fullscreen the client never asked for.
///
/// Every other mode test here drives [`Shell::set_mode`] and then watches for
/// the answer. A compositor does not need to be asked: sway will fullscreen a
/// window on a keybinding, a rule, or an IPC message, and the client's first
/// news of it is a configure. The seam's requested/effective split is what has
/// to survive that — `requested_mode` must still say what *we* asked for, so
/// `mode_request_honoured` cannot start reporting true for a request nobody
/// made.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn a_fullscreen_the_client_never_asked_for_arrives_as_a_resize() {
    let mut session = Session::open();
    let window = session.create_mapped(&desc("crcbl e2e imposed", LogicalSize::new(640.0, 360.0)));
    let before = session.size(window).expect("configured");
    assert_ne!(
        before, OUTPUT_SIZE,
        "the sway config floats this app_id; a tiled window already fills the \
         output and this test could not fail",
    );
    session.take_names();

    assert!(
        wm_fullscreen(APP_ID, true),
        "swaymsg ships with sway; without it there is no way to make the \
         compositor impose a mode",
    );
    session.pump_until("the imposed fullscreen configure", |session| {
        session.size(window) == Some(OUTPUT_SIZE)
    });

    let first = session.monitor_named(OUTPUT_NAME).id;
    let state = session.shell.window_state(window).expect("live");
    assert_eq!(
        state.effective_mode(),
        Some(DisplayMode::Borderless {
            monitor: Some(first)
        }),
        "the compositor's answer is what effective_mode reports, and it names \
         the output the surface is on",
    );
    assert_eq!(
        state.requested_mode,
        DisplayMode::Windowed,
        "nothing asked for this, so the request is still the one we made",
    );
    assert!(
        !state.mode_request_honoured(),
        "an imposed mode is not a request being honoured",
    );
    assert!(
        session.names().contains(&"Resized"),
        "the imposed mode arrived as a Resized: {:?}",
        session.names()
    );

    // And it comes back off the same way, so a game that reconfigured its
    // swapchain for the imposed size gets told to undo it.
    session.take_names();
    assert!(wm_fullscreen(APP_ID, false));
    session.pump_until("the windowed configure", |session| {
        session
            .shell
            .window_state(window)
            .expect("live")
            .effective_mode()
            == Some(DisplayMode::Windowed)
    });
    assert_eq!(
        session.size(window),
        Some(before),
        "leaving an imposed fullscreen restores the pre-fullscreen geometry",
    );

    session.shell.destroy_window(window).expect("destroy");
}

/// A compositor-driven resize, produced by driving sway itself.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn a_compositor_resize_arrives_as_a_resized_event() {
    let mut session = Session::open();
    let window = session.create_mapped(&desc("crcbl e2e resize", LogicalSize::new(640.0, 360.0)));
    let before = session.size(window).expect("configured");
    // Mapping is also what makes the window focusable: `xdg_toplevel.state`
    // gains `activated`, which is the only focus signal there is without a
    // `wl_seat`.
    let after_map = session.take_names();
    assert!(
        after_map.contains(&"Focus"),
        "a mapped window is activated: {after_map:?}"
    );
    assert!(session.shell.window_state(window).expect("live").focused);

    assert!(
        wm_resize(APP_ID, 1024, 768),
        "swaymsg ships with sway; without it there is no way to make the \
         compositor resize a client, and a skipped assertion here would hide \
         the whole resize path"
    );

    session.pump_until("a compositor-driven resize", |session| {
        session.size(window).is_some_and(|size| size != before)
    });
    let after = session.size(window).expect("configured");
    assert_ne!(after, before);
    assert!(
        session.names().contains(&"Resized"),
        "the resize arrived as an event, not only as state: {:?}",
        session.names()
    );
    let event = session
        .events
        .iter()
        .rev()
        .find_map(|event| match event {
            ShellEvent::Resized { size, .. } => Some(*size),
            _ => None,
        })
        .expect("Resized");
    assert_eq!(event, after, "the event and the snapshot agree");
    // A compositor restates the whole state set on every configure. A backend
    // that did not diff would report a focus change on each resize, and the
    // action layer would clear every held key mid-drag.
    assert!(
        !session.names().contains(&"Focus"),
        "a resize is not a focus change: {:?}",
        session.names()
    );

    session.shell.destroy_window(window).expect("destroy");
}

/// Closing is a question the application answers, on a real window manager.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn a_close_request_is_a_question_and_keep_really_keeps() {
    let mut session = Session::open();
    let window = session.create_mapped(&desc("crcbl e2e close", LogicalSize::new(500.0, 400.0)));
    session.take_names();

    assert!(wm_close(APP_ID), "swaymsg kill sends xdg_toplevel.close");
    session.pump_until("the compositor's close request", |session| {
        session.names().contains(&"CloseRequested")
    });
    assert!(
        session
            .shell
            .window_state(window)
            .expect("still open")
            .close_pending,
        "the request is outstanding until it is answered"
    );

    session
        .shell
        .reply_close_request(window, CloseReply::Keep)
        .expect("keep");
    assert!(
        session.shell.window_state(window).is_ok(),
        "Keep means the window stays open — a shell that closed it first has \
         already lost the unsaved-changes argument"
    );
    assert!(
        session
            .shell
            .reply_close_request(window, CloseReply::Keep)
            .is_err(),
        "replying twice is a caller state-machine bug, not a no-op"
    );

    // And Close really closes. The first `CloseRequested` is still in the list,
    // and a probe that merely looks for the name would be satisfied by it — so
    // the wait below would not wait, and `reply_close_request` would be
    // answering a request the compositor has not sent yet. Clearing first is
    // what makes the probe demand a *new* one.
    session.take_names();
    assert!(wm_close(APP_ID));
    session.pump_until("a second close request", |session| {
        session.names().contains(&"CloseRequested")
    });
    session
        .shell
        .reply_close_request(window, CloseReply::Close)
        .expect("close");
    assert!(
        session.shell.window_state(window).is_err(),
        "the handle is stale afterwards"
    );
    session.pump();
    assert!(session.names().contains(&"WindowDestroyed"));
}

/// Monitors come from `wl_output`, with the geometry the sway config declares.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn monitors_are_enumerated_from_wl_output() {
    let session = Session::open();
    let monitors = session.shell.monitors();
    assert_eq!(
        monitors.len(),
        2,
        "the config declares two HEADLESS outputs"
    );
    assert_eq!(
        monitors.iter().filter(|monitor| monitor.is_primary).count(),
        1,
        "exactly one primary, whichever output the compositor advertised first"
    );

    let monitor = session.monitor_named(OUTPUT_NAME);
    assert_eq!(monitor.size(), OUTPUT_SIZE);
    // The compositor sent `wl_output.name`, so the name is its connector and
    // not a `wl-output-N` the backend made up.
    assert_eq!(monitor.connector.as_deref(), Some(OUTPUT_NAME));
    assert_eq!(
        monitor.work_area, monitor.bounds,
        "Wayland has no work area"
    );
    assert!(
        (monitor.refresh_hz() - 60.0).abs() < 1.0,
        "60Hz was declared, got {}",
        monitor.refresh_hz()
    );
    assert!(monitor.scale_factor >= 1.0);

    // The second one is a *different* size, which is what makes every
    // assertion about "which monitor" below capable of failing.
    let second = session.monitor_named(SECOND_OUTPUT_NAME);
    assert_eq!(second.size(), SECOND_OUTPUT_SIZE);
    assert_eq!(second.connector.as_deref(), Some(SECOND_OUTPUT_NAME));
    assert_ne!(second.id, monitor.id, "two outputs, two ids");

    // The ids round-trip through the lookup the seam provides.
    for wanted in [monitor.id, second.id] {
        assert_eq!(
            session.shell.monitor(wanted).map(|found| found.id),
            Some(wanted)
        );
    }
}

/// Capabilities describe this slice, and the operations behind the missing ones
/// fail with the error that names them.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn capabilities_are_honest_about_what_the_compositor_advertises() {
    let mut session = Session::open();
    let caps = session.shell.caps();
    assert!(caps.contains(ShellCaps::EVENT_WAIT));
    assert!(caps.contains(ShellCaps::MULTI_WINDOW));
    // Permanently absent: Wayland forbids both by design.
    assert!(!caps.contains(ShellCaps::POINTER_WARP));
    assert!(!caps.contains(ShellCaps::WINDOW_POSITION));
    // P0.5b bound the protocols behind these, and sway advertises all of them.
    assert!(caps.contains(ShellCaps::POINTER_LOCK));
    assert!(caps.contains(ShellCaps::POINTER_CONFINE));
    assert!(caps.contains(ShellCaps::RAW_POINTER_MOTION));
    assert!(
        caps.has_mouselook(),
        "aim input needs lock *and* raw motion"
    );
    assert!(caps.contains(ShellCaps::HW_UPSCALE), "wp_viewporter");
    assert!(caps.contains(ShellCaps::FRACTIONAL_SCALE));
    assert!(
        caps.contains(ShellCaps::SERVER_DECORATIONS),
        "xdg-decoration"
    );
    assert!(
        caps.contains(ShellCaps::TEXT_COMPOSE),
        "libxkbcommon resolved"
    );
    assert!(
        caps.contains(ShellCaps::TEXT_IME),
        "sway offers zwp_text_input_manager_v3, which the input-method tests use"
    );
    assert!(
        caps.contains(ShellCaps::PANEL | ShellCaps::PANEL_EXCLUSIVE_KEYBOARD),
        "sway offers layer-shell, which holds an exclusive panel's keyboard"
    );
    assert!(
        caps.contains(ShellCaps::CURSOR_SHAPE),
        "sway offers wp_cursor_shape_manager_v1"
    );
    // P0.5c: both come from `wl_data_device_manager`, which sway advertises.
    assert!(caps.contains(ShellCaps::CLIPBOARD));
    assert!(caps.contains(ShellCaps::DRAG_DROP));
    // Wayland has no aspect hint at all — the renderer letterboxes instead.
    assert!(!caps.contains(ShellCaps::ASPECT_HINT_HONORED));

    let window = session.create(&desc("crcbl e2e caps", LogicalSize::new(400.0, 300.0)));
    assert!(
        session
            .shell
            .warp_pointer(window, crcbl_shell::PhysicalPoint::new(1.0, 1.0))
            .is_err(),
        "a missing capability produces an error naming it, not a silent no-op"
    );

    // This window is unmapped, so it has never had keyboard focus, so the
    // compositor has never told this client what is on the clipboard. That is
    // *not* an empty clipboard, and the seam now says so in two ways.
    assert!(
        !session.shell.clipboard_readable(window),
        "a window that cannot receive wl_data_device.selection is not readable"
    );
    let request = session
        .shell
        .clipboard_request(window, crcbl_shell::MimeType::TextUtf8)
        .expect("the capability is present, so the read is accepted");
    // Held rather than answered: obligation 5. It still *ends*, which is
    // obligation 4 — a request with no answer is a UI stuck on "pasting…".
    session.pump_until("the held read to give up", |session| {
        session.clipboard_answer(request).is_some()
    });
    let (mime, content) = session.clipboard_answer(request).expect("answered");
    assert_eq!(
        content,
        crcbl_shell::ClipboardContent::Unavailable,
        "never readable is not the same as empty"
    );
    assert!(
        mime.matches(crcbl_shell::MimeType::TextUtf8),
        "the answer names the format that was asked for"
    );
    // Title and constraints are in this slice and must work.
    session.shell.set_title(window, "renamed").expect("title");
    session
        .shell
        .set_constraints(window, SizeConstraints::min(LogicalSize::new(320.0, 240.0)))
        .expect("constraints");
    session.shell.destroy_window(window).expect("destroy");
}

/// Two windows on one connection, since `MULTI_WINDOW` is advertised.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn a_second_window_is_configured_independently() {
    let mut session = Session::open();
    let first = session.create(&desc("crcbl e2e one", LogicalSize::new(320.0, 240.0)));
    let second = session.create(&desc("crcbl e2e two", LogicalSize::new(800.0, 480.0)));

    session.pump_until("both windows configured", |session| {
        session.size(first).is_some() && session.size(second).is_some()
    });
    let scale = session
        .shell
        .window_state(first)
        .expect("live")
        .scale_factor()
        .expect("configured");
    assert_eq!(
        session.size(first),
        Some(LogicalSize::new(320.0, 240.0).to_physical(scale))
    );
    assert_eq!(
        session.size(second),
        Some(LogicalSize::new(800.0, 480.0).to_physical(scale))
    );
    assert_ne!(
        session.shell.surface_target(first).expect("live"),
        session.shell.surface_target(second).expect("live"),
        "each window has its own wl_surface"
    );

    // Destroying one leaves the other alone, and its handle goes stale cleanly.
    session.shell.destroy_window(first).expect("destroy");
    assert!(session.shell.window_state(first).is_err());
    assert!(session.shell.window_state(second).is_ok());
    session.shell.destroy_window(second).expect("destroy");
}

/// A global the compositor withdraws is let go of, and binding it again when it
/// returns keeps the session.
///
/// `wl_registry.global_remove` leaves the bound object inert: the compositor
/// ignores requests to it, and a client that keeps the proxy in its slot has a
/// factory that silently makes nothing. Worse, the slot being non-null is what
/// [`GlobalHotplug`]'s backend uses to decide a global is already bound, so the
/// *replacement* the compositor advertises would never be taken up — leaving a
/// shell that can never open another window on a connection that is otherwise
/// perfectly healthy.
///
/// `xdg_wm_base` is the one to test it on because it is the global a window is
/// made of, and because letting go of it is the case with a trap in it: its own
/// destructor is a protocol error while any `xdg_surface` is still alive, so a
/// backend that tidied up the obvious way would disconnect the client — the
/// exact failure it was trying to avoid. The window created before the
/// withdrawal is still here at the end for that reason.
///
/// See [`GlobalHotplug`] for what is synthetic here: the two registry events,
/// and nothing else. Every proxy is real and so is the compositor.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn a_withdrawn_global_is_bound_again_when_the_compositor_re_advertises_it() {
    let mut hotplug =
        GlobalHotplug::open().expect("the harness exported WAYLAND_DISPLAY for a live sway");
    let mut events = Vec::new();
    let size = LogicalSize::new(320.0, 240.0);

    let before = hotplug
        .shell()
        .create_window(&desc("crcbl e2e hotplug", size))
        .expect("create_window");
    hotplug.shell().pump(&mut |event| events.push(event));

    let (name, version) = hotplug
        .withdraw("xdg_wm_base")
        .expect("a shell that opened at all has xdg_wm_base bound");
    hotplug.shell().pump(&mut |event| events.push(event));

    // Let go of: the request that needs the global fails **by name**, rather
    // than marshalling on an object the compositor has retired.
    let refused = hotplug
        .shell()
        .create_window(&desc("crcbl e2e refused", size));
    assert!(
        matches!(&refused, Err(ShellError::WindowCreation(detail)) if detail.contains("xdg_wm_base")),
        "expected a named refusal while the global is gone, got {refused:?}"
    );
    // And the window that already existed is not collateral: its own objects
    // outlive the factory, which is what `xdg_wm_base.destroy`'s
    // `defunct_surfaces` error exists to protect.
    hotplug
        .shell()
        .set_title(before, "crcbl e2e hotplug, still here")
        .expect("the window from before the withdrawal is still live");

    // The same global, back again.
    hotplug.readvertise(name, "xdg_wm_base", version);
    hotplug.shell().pump(&mut |event| events.push(event));

    let after = hotplug
        .shell()
        .create_window(&desc("crcbl e2e rebound", size))
        .expect("the global is back, so a window can be made again");
    // The end of the story, and the only part a client cannot fake: the
    // compositor configures the new window. That answer arrives over the
    // connection this whole exercise could have cost us, through an
    // `xdg_surface` made by the global that was rebound.
    let deadline = Instant::now() + WAIT;
    loop {
        hotplug.shell().pump(&mut |event| events.push(event));
        if hotplug
            .shell()
            .window_state(after)
            .is_ok_and(|state| state.is_configured())
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "timed out after {WAIT:?} waiting for the rebound window's first \
             configure; events so far: {:?}",
            events.iter().map(ShellEvent::name).collect::<Vec<_>>()
        );
        hotplug.shell().wait_events(Some(Duration::from_millis(20)));
    }

    hotplug.shell().destroy_window(after).expect("destroy");
    hotplug.shell().destroy_window(before).expect("destroy");
}

/// A `wl_output.name` that arrives after the output settled reaches the
/// monitor list, under a `MonitorsChanged`, with no `wl_output.done` behind it.
///
/// See [`GlobalHotplug::announce_output_name`] for what is synthetic: the one
/// event, for a real output proxy on a real connection.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn a_late_output_name_updates_the_connector_and_announces_it() {
    /// Not a name the harness's compositor uses, so the update is visible.
    const LATE: &str = "DP-LATE-1";
    let mut hotplug =
        GlobalHotplug::open().expect("the harness exported WAYLAND_DISPLAY for a live sway");
    let mut events = Vec::new();
    hotplug.shell().pump(&mut |event| events.push(event));
    let monitor = hotplug
        .shell()
        .monitors()
        .iter()
        .find(|monitor| monitor.name == SECOND_OUTPUT_NAME)
        .map(|monitor| monitor.id)
        .expect("the config declares the second output");
    events.clear();

    assert!(hotplug.announce_output_name(monitor, LATE));
    hotplug.shell().pump(&mut |event| events.push(event));

    let updated = hotplug.shell().monitor(monitor).expect("still connected");
    assert_eq!(updated.connector.as_deref(), Some(LATE));
    assert_eq!(
        updated.name, LATE,
        "`name` follows `wl_output.name` as before"
    );
    assert!(
        events.contains(&ShellEvent::MonitorsChanged),
        "the new name is announced, not left for the next unrelated change: {:?}",
        events.iter().map(ShellEvent::name).collect::<Vec<_>>()
    );
}

/// A connector `wl_output.name` reported stands against the
/// `zxdg_output_v1.name` fallback and against an empty `wl_output.name`, and
/// neither announces a change.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn a_reported_connector_survives_an_xdg_name_and_an_empty_name() {
    let mut hotplug =
        GlobalHotplug::open().expect("the harness exported WAYLAND_DISPLAY for a live sway");
    let mut events = Vec::new();
    hotplug.shell().pump(&mut |event| events.push(event));
    let monitor = hotplug
        .shell()
        .monitors()
        .iter()
        .find(|monitor| monitor.name == SECOND_OUTPUT_NAME)
        .map(|monitor| monitor.id)
        .expect("the config declares the second output");
    events.clear();

    // `zxdg_output_v1.name` is only the fallback for a `wl_output` without
    // one; sway binds `wl_output` 4, so its name stands.
    assert!(hotplug.announce_xdg_output_name(monitor, "XDG-NAME-1"));
    assert!(hotplug.announce_output_name(monitor, ""));
    hotplug.shell().pump(&mut |event| events.push(event));

    let monitor = hotplug.shell().monitor(monitor).expect("still connected");
    assert_eq!(monitor.connector.as_deref(), Some(SECOND_OUTPUT_NAME));
    assert_eq!(monitor.name, SECOND_OUTPUT_NAME);
    assert!(
        !events.contains(&ShellEvent::MonitorsChanged),
        "nothing changed, so nothing is announced: {:?}",
        events.iter().map(ShellEvent::name).collect::<Vec<_>>()
    );
}

/// How many [`ShellEvent::FrameReady`] in `events` answer `window`.
fn frames_for(events: &[ShellEvent], window: WindowId) -> usize {
    events
        .iter()
        .filter(|event| matches!(event, ShellEvent::FrameReady { window: w } if *w == window))
        .count()
}

/// The compositor answers a frame request after the commit that carries it:
/// once however many requests shared it, again for a request made after the
/// answer, and not at all for a window destroyed first.
///
/// Each commit is [`map_window`](crcbl_shell::wayland_test_support::map_window)
/// attaching a fresh buffer, which stands in for the swapchain's present.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn a_frame_request_is_answered_after_the_next_commit() {
    /// Long enough for a second answer to have arrived had there been one:
    /// several of the output's refreshes.
    const QUIET: Duration = Duration::from_millis(300);

    let mut session = Session::open();
    assert!(
        session.shell.caps().contains(ShellCaps::FRAME_CALLBACK),
        "wl_surface.frame is core protocol"
    );
    let window = session.create_mapped(&desc("crcbl e2e frame", LogicalSize::new(640.0, 360.0)));
    let commit = |session: &Session| {
        crcbl_shell::wayland_test_support::map_window(&*session.shell, window)
            .expect("commit a buffer");
    };
    let quiet = |session: &mut Session| {
        let until = Instant::now() + QUIET;
        while Instant::now() < until {
            session.pump();
            session.shell.wait_events(Some(Duration::from_millis(20)));
        }
    };

    session.take_names();
    session.shell.request_frame(window).expect("a frame");
    session.shell.request_frame(window).expect("the same frame");
    commit(&session);
    session.pump_until("the frame callback", |session| {
        frames_for(&session.events, window) > 0
    });
    quiet(&mut session);
    assert_eq!(
        frames_for(&session.events, window),
        1,
        "two requests before the answer share it: {:?}",
        session.names()
    );

    session.take_names();
    session.shell.request_frame(window).expect("the next frame");
    commit(&session);
    session.pump_until("the second frame callback", |session| {
        frames_for(&session.events, window) > 0
    });

    session.take_names();
    session.shell.request_frame(window).expect("a frame");
    commit(&session);
    session.shell.destroy_window(window).expect("destroy");
    quiet(&mut session);
    assert_eq!(
        frames_for(&session.events, window),
        0,
        "the request went with the window: {:?}",
        session.names()
    );
    assert!(matches!(
        session.shell.request_frame(window),
        Err(ShellError::InvalidWindow { .. })
    ));
}

/// Powers `HEADLESS-1` back on when the powered-off test is done, however it
/// ends.
struct OutputPower;

impl Drop for OutputPower {
    fn drop(&mut self) {
        wm_output_power(OUTPUT_NAME, true);
    }
}

/// **An output that is off answers no frame request until it is back on.** A
/// compositor sends `wl_callback.done` when it shows the surface, and a
/// powered-off (DPMS) output shows nothing, so a loop waiting on `FrameReady`
/// sleeps rather than rendering for nobody, and wakes when the display does.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn a_frame_request_waits_while_the_output_is_off() {
    /// Several refreshes at the output's rate: long enough that an answer
    /// would have come had the output been on.
    const QUIET: Duration = Duration::from_millis(500);

    let mut session = Session::open();
    let window = session.create_mapped(&desc("crcbl e2e dark", LogicalSize::new(640.0, 360.0)));
    let commit = |session: &Session| {
        crcbl_shell::wayland_test_support::map_window(&*session.shell, window)
            .expect("commit a buffer");
    };

    let _restore = OutputPower;
    assert!(
        wm_output_power(OUTPUT_NAME, false),
        "sway powers an output off through IPC"
    );
    session.take_names();
    session.shell.request_frame(window).expect("a frame");
    commit(&session);
    let until = Instant::now() + QUIET;
    while Instant::now() < until {
        session.pump();
        session.shell.wait_events(Some(Duration::from_millis(20)));
    }
    assert_eq!(
        frames_for(&session.events, window),
        0,
        "a powered-off output shows nothing, so it answers nothing: {:?}",
        session.names()
    );

    assert!(wm_output_power(OUTPUT_NAME, true));
    session.pump_until("the frame once the output is back", |session| {
        frames_for(&session.events, window) > 0
    });
    session.shell.destroy_window(window).expect("destroy");
}

/// `xdg_output` gives a monitor layout the mode alone cannot.
///
/// **The layout is the thing `wl_output.mode` cannot tell you.** A mode says
/// how big a display is; only `xdg_output` says where it sits relative to the
/// others, and with one output every wrong answer and the right one are all
/// `0, 0`. Two outputs side by side make the second one's `x` a number that has
/// to have come from somewhere.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn monitor_bounds_come_from_xdg_output() {
    let session = Session::open();
    let monitor = session.monitor_named(OUTPUT_NAME);
    assert_eq!(
        monitor.bounds.x, 0,
        "the config puts the first output at the origin"
    );
    assert_eq!(monitor.bounds.y, 0);
    assert_eq!(monitor.size(), OUTPUT_SIZE);
    assert!(
        (monitor.scale_factor - 1.0).abs() < 1e-9,
        "scale 1: mode and logical size agree, got {}",
        monitor.scale_factor
    );

    let second = session.monitor_named(SECOND_OUTPUT_NAME);
    assert_eq!(
        second.bounds.x, SECOND_OUTPUT_X,
        "the config puts the second output to the right of the first"
    );
    assert_eq!(second.bounds.y, 0);
    assert_eq!(second.size(), SECOND_OUTPUT_SIZE);

    // One coordinate space, so the two do not overlap. A backend that reported
    // each output's own origin would put both at 0,0 and pass everything above
    // except this.
    assert!(
        second.bounds.x
            >= monitor.bounds.x + i32::try_from(monitor.bounds.width).expect("a screen width"),
        "the outputs are side by side in one space: {:?} and {:?}",
        monitor.bounds,
        second.bounds
    );

    // Still not a window position, and the capability still says so.
    assert!(
        !session.shell.caps().contains(ShellCaps::WINDOW_POSITION),
        "xdg_output places monitors, not windows"
    );
}

/// A fullscreen request naming the second monitor lands on the second monitor.
///
/// **The `monitor` field is the only part of `DisplayMode::Borderless` that a
/// single-output test cannot check.** With one display every value of it —
/// `None`, and the one id there is — produces the same window at the same size,
/// so a backend that dropped the field on the floor would pass. Here the two
/// outputs are different sizes, so the extent the compositor configures says
/// which one it used.
///
/// Wayland's `set_fullscreen` takes the output as a *hint* the compositor may
/// ignore, which is why this asserts through `mode_request_honoured` and the
/// size rather than assuming. sway honours it.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn borderless_on_a_named_monitor_uses_that_monitor() {
    // **sway's focused workspace outlives the process that moved it.** Every
    // test here runs against one compositor, and a window fullscreened onto the
    // second output leaves the focus there — so the next test's window opens on
    // a 1280x720 display and waits out its deadline for a 1920x1080 configure.
    // The same shape as the X11 suite's pointer, in a different compositor.
    let _restore = FocusedWorkspace;
    let mut session = Session::open();
    let window = session.create_mapped(&desc("second monitor", LogicalSize::new(640.0, 360.0)));
    let second = session.monitor_named(SECOND_OUTPUT_NAME).id;
    assert_ne!(
        session.size(window),
        Some(SECOND_OUTPUT_SIZE),
        "the windowed size must differ from the answer, or the assertion below \
         cannot fail"
    );

    session
        .shell
        .set_mode(
            window,
            DisplayMode::Borderless {
                monitor: Some(second),
            },
        )
        .expect("set_mode");
    // Waiting on the *answer*, not on the size: `wl_surface.enter` for the
    // monitor the window landed on arrives after the configure that resized
    // it, so a test that asserted the moment the extent changed would read the
    // monitor the window came from. Which is the ordering the backend's
    // `surface_output_changed` refresh exists for.
    session.pump_until("the compositor's answer", |session| {
        session
            .shell
            .window_state(window)
            .is_ok_and(|state| state.mode_request_honoured())
    });

    let state = session.shell.window_state(window).expect("state");
    assert!(
        state.mode_request_honoured(),
        "the compositor put it on the monitor that was asked for, so the \
         request is honoured: asked for {second:?}, effective {:?}, monitors \
         {:?}",
        state.effective_mode(),
        session
            .shell
            .monitors()
            .iter()
            .map(|monitor| (monitor.id, monitor.name.clone(), monitor.size()))
            .collect::<Vec<_>>()
    );
    assert_eq!(
        state.size(),
        Some(SECOND_OUTPUT_SIZE),
        "and the extent is the second output's, not the first's"
    );

    session.shell.destroy_window(window).expect("destroy");
}

/// A fullscreen request naming a monitor that is not there is refused by name.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn borderless_on_a_monitor_that_is_not_there_is_refused() {
    let mut session = Session::open();
    let window = session.create_mapped(&desc("no such monitor", LogicalSize::new(640.0, 360.0)));
    let absent = crcbl_shell::MonitorId(u32::MAX);
    let error = session
        .shell
        .set_mode(
            window,
            DisplayMode::Borderless {
                monitor: Some(absent),
            },
        )
        .expect_err("there is no such output");
    assert!(
        matches!(error, ShellError::NoSuchMonitor(id) if id == absent.0),
        "the error names the monitor: {error}"
    );
    let error = session
        .shell
        .create_window(&WindowDesc {
            mode: DisplayMode::Borderless {
                monitor: Some(absent),
            },
            ..desc("no such monitor either", LogicalSize::new(640.0, 360.0))
        })
        .expect_err("there is no such output");
    assert!(
        matches!(error, ShellError::NoSuchMonitor(id) if id == absent.0),
        "the error names the monitor: {error}"
    );
    session.shell.destroy_window(window).expect("destroy");
}

/// Puts sway's focus back on the first output's workspace when a test that
/// moved it is done, however it ends.
struct FocusedWorkspace;

impl Drop for FocusedWorkspace {
    fn drop(&mut self) {
        wm_focus_first_output();
    }
}

/// The finding this slice was asked for: what a real compositor does about
/// fractional scale, and whether the seam's model survives it.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn a_fractional_output_scale_reaches_the_window_as_a_non_integer_factor() {
    let mut session = Session::open();
    let window = session.create_mapped(&desc("crcbl e2e scale", LogicalSize::new(640.0, 360.0)));
    let before = session
        .shell
        .window_state(window)
        .expect("live")
        .scale_factor()
        .expect("configured");
    assert!(
        (before - 1.0).abs() < 1e-9,
        "the output starts at scale 1, got {before}"
    );

    let _restore = OutputScale;
    assert!(
        wm_output_scale(OUTPUT_NAME, "1.5"),
        "sway scales an output through IPC"
    );
    session.pump_until("the compositor's preferred scale", |session| {
        session
            .shell
            .window_state(window)
            .expect("live")
            .scale_factor()
            .is_some_and(|scale| (scale - 1.0).abs() > 1e-9)
    });

    let state = session.shell.window_state(window).expect("live");
    let scale = state.scale_factor().expect("configured");
    assert!(
        (scale - 1.5).abs() < 1e-9,
        "fractional-scale-v1 reports 180/120 = 1.5, not the integer 2 that \
         `wl_output.scale` would have said; got {scale}"
    );
    assert!(
        session.names().contains(&"ScaleFactorChanged"),
        "the change arrived as an event, not only as state: {:?}",
        session.names()
    );
    // The size that comes with it is a real buffer size, and it is the one the
    // seam's rounding produces from the logical size the compositor asked for.
    let size = state.size().expect("configured");
    assert!(
        !size.is_empty() && size.width > 0,
        "a scaled window still has an extent: {size:?}"
    );

    // The monitor's own scale is fractional too, which `wl_output.scale` alone
    // could never say.
    session.pump_until("the monitor list to catch up", |session| {
        (session.monitor_named(OUTPUT_NAME).scale_factor - 1.5).abs() < 1e-9
    });
    let monitor = session.monitor_named(OUTPUT_NAME);
    assert_eq!(
        monitor.size(),
        OUTPUT_SIZE,
        "the monitor's *size* is still the mode — 1920x1080 device pixels — \
         while its scale came from xdg_output's 1280x720 logical size. Taking \
         the size from xdg_output too would shrink every monitor by the scale."
    );
    assert_eq!(
        monitor.bounds.x, 0,
        "the scaled output is still at the origin"
    );
    assert!(
        (session.monitor_named(SECOND_OUTPUT_NAME).scale_factor - 1.0).abs() < 1e-9,
        "and the other output was not scaled with it"
    );

    // And a shell opened *now* sees the fractional scale from its very first
    // `monitors()` call, with no pumping at all. That is the startup path
    // rather than the hotplug one: `open` binds `wl_output` and
    // `zxdg_output_manager_v1` in one round trip and can only create the
    // `zxdg_output_v1` afterwards, so the logical geometry lands a round trip
    // behind the mode. A backend that published monitors once and never
    // reconciled would report the integer 2 here for the whole session.
    let fresh = Session::open();
    let fresh_monitor = fresh.monitor_named(OUTPUT_NAME);
    assert!(
        (fresh_monitor.scale_factor - 1.5).abs() < 1e-9,
        "a freshly opened shell already knows the output is at 1.5, got {}",
        fresh_monitor.scale_factor
    );
    assert_eq!(fresh_monitor.size(), OUTPUT_SIZE);
    drop(fresh);

    session.shell.destroy_window(window).expect("destroy");
}

/// The decoration negotiation happened, and sway is drawing them.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn server_side_decorations_are_negotiated_rather_than_assumed() {
    let mut session = Session::open();
    assert!(
        session.shell.caps().contains(ShellCaps::SERVER_DECORATIONS),
        "sway advertises zxdg_decoration_manager_v1"
    );
    let window = session.create_mapped(&desc(
        "crcbl e2e decoration",
        LogicalSize::new(500.0, 400.0),
    ));

    // Asked externally rather than by reading our own field back: sway reports
    // `"border": "csd"` for a client that decorates itself, and the configured
    // border otherwise. If the negotiation had silently failed, this would say
    // `csd` and the engine would have shipped an undecorated window.
    let tree = crcbl_spawn::command("swaymsg")
        .args(["-t", "get_tree", "-r"])
        .output()
        .expect("swaymsg ships with sway");
    let tree = String::from_utf8_lossy(&tree.stdout);
    let window_entry = tree
        .split(&format!("\"app_id\": \"{APP_ID}\""))
        .nth(1)
        .map(|tail| tail.to_string())
        .or_else(|| {
            tree.split(APP_ID)
                .nth(1)
                .map(std::string::ToString::to_string)
        })
        .expect("the mapped window is in sway's tree");
    let _ = window_entry;
    assert!(
        !tree.contains("\"border\": \"csd\""),
        "the compositor accepted server-side decorations; a `csd` border would \
         mean it refused and the window has no title bar at all"
    );

    session.shell.destroy_window(window).expect("destroy");
}
