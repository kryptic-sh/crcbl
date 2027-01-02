//! Unit tests for the headless shell.

use super::*;
use crate::{
    AspectRatio,
    ClipboardOffer,
    CloseReply,
    PhysicalPoint,
    Shell,
    ShellWaker,
    WindowDesc,
    WindowState,
};
use crcbl_core::SurfaceTarget;
use crcbl_core::input::{
    ButtonState,
    ContactId,
    PointerButton,
    ScrollDelta,
    TouchPhase,
};

/// A shell plus an *unconfigured* window — the state every window starts in.
fn shell_with_window() -> (HeadlessShell, WindowId) {
    let mut shell = HeadlessShell::new();
    let window = shell
        .create_window(&WindowDesc::default())
        .expect("headless window creation never fails");
    (shell, window)
}

/// A shell plus a window that has been through the configure handshake.
fn shell_with_configured_window() -> (HeadlessShell, WindowId) {
    let (mut shell, window) = shell_with_window();
    settle(&mut shell);
    assert!(shell.window_state(window).expect("state").is_configured());
    (shell, window)
}

/// Pumps until nothing new arrives, discarding events.
fn settle(shell: &mut HeadlessShell) {
    for _ in 0..8 {
        let mut seen = 0;
        shell.pump(&mut |_| seen += 1);
        if seen == 0 && shell.windows.iter().all(|(_, w)| w.pending.is_none()) {
            return;
        }
    }
    panic!("the shell never settled");
}

fn drain(shell: &mut HeadlessShell) -> Vec<ShellEvent> {
    let mut events = Vec::new();
    shell.pump(&mut |event| events.push(event));
    events
}

fn names(events: &[ShellEvent]) -> Vec<&'static str> {
    events.iter().map(ShellEvent::name).collect()
}

/// The shape a P1 swapchain-creating consumer has: it needs an extent, and
/// there is no extent before the first configure.
fn create_swapchain(state: &WindowState) -> Result<PhysicalSize, &'static str> {
    let size = state.size().ok_or("window is not configured yet")?;
    if size.is_empty() {
        return Err("zero-extent swapchain");
    }
    Ok(size)
}

// ------------------------------------------------------------- activation

/// A backend with no activation tokens answers `None` for a live window
/// and refuses a stale one, which is the trait's default.
#[test]
fn a_backend_without_activation_answers_none() {
    let (mut shell, window) = shell_with_window();
    assert_eq!(shell.activation_token(window).expect("a live window"), None);
    shell.destroy_window(window).expect("destroy");
    assert!(matches!(
        shell.activation_token(window),
        Err(ShellError::InvalidWindow { .. })
    ));
}

// ------------------------------------------------------------ accessibility

/// A tree reaches the pretend reader only while it reads, and each start
/// and stop is one event: what a program that sends every frame relies on.
#[cfg(feature = "accesskit")]
#[test]
fn a_tree_reaches_the_reader_only_while_it_reads() {
    use accesskit::{
        Action,
        ActionRequest,
        Node,
        NodeId,
        Role,
        TreeId,
        TreeInfo,
        TreeUpdate,
    };

    let (mut shell, window) = shell_with_configured_window();
    let update = |label: &str| TreeUpdate {
        nodes: vec![(NodeId(1), {
            let mut node = Node::new(Role::Window);
            node.set_label(label);
            node
        })],
        tree: Some(TreeInfo::new(NodeId(1))),
        tree_id: TreeId::ROOT,
        focus: NodeId(1),
    };

    shell
        .update_accessibility(window, update("unread"))
        .expect("update");
    assert_eq!(shell.accessibility_updates(window).expect("updates"), None);

    shell.activate_accessibility(window).expect("activate");
    shell
        .activate_accessibility(window)
        .expect("activate twice");
    shell
        .update_accessibility(window, update("read"))
        .expect("update");
    let click = ActionRequest {
        action: Action::Click,
        target_tree: TreeId::ROOT,
        target_node: NodeId(1),
        data: None,
    };
    shell
        .request_accessibility_action(window, click.clone())
        .expect("action");
    assert_eq!(
        shell.accessibility_updates(window).expect("updates"),
        Some(&[update("read")][..])
    );
    let events = drain(&mut shell);
    assert_eq!(
        names(&events),
        ["AccessibilityActivated", "AccessibilityAction"]
    );
    assert_eq!(
        events[1],
        ShellEvent::AccessibilityAction {
            window,
            request: click
        }
    );

    shell.deactivate_accessibility(window).expect("deactivate");
    shell
        .deactivate_accessibility(window)
        .expect("deactivate twice");
    shell
        .update_accessibility(window, update("gone"))
        .expect("update");
    assert_eq!(shell.accessibility_updates(window).expect("updates"), None);
    assert_eq!(names(&drain(&mut shell)), ["AccessibilityDeactivated"]);
}

// ---------------------------------------------------------------- configure

#[test]
fn a_new_window_has_no_size_until_a_later_pump() {
    let (mut shell, window) = shell_with_window();

    // Nothing has been reported. Not "0x0", not "the requested size" —
    // nothing.
    let state = shell.window_state(window).expect("state");
    assert!(!state.is_configured());
    assert_eq!(state.size(), None);
    assert_eq!(state.scale_factor(), None);
    assert_eq!(state.effective_mode(), None);
    assert_eq!(state.requested_mode, DisplayMode::Windowed);

    // The default delay is one pump: the first delivers nothing.
    assert_eq!(drain(&mut shell), Vec::new());
    assert!(!shell.window_state(window).expect("state").is_configured());

    // The second delivers the configure.
    let events = drain(&mut shell);
    assert_eq!(
        events,
        vec![ShellEvent::Resized {
            window,
            size: PhysicalSize::new(1280, 720),
            scale_factor: 1.0,
        }]
    );
    let state = shell.window_state(window).expect("state");
    assert_eq!(state.size(), Some(PhysicalSize::new(1280, 720)));
    assert_eq!(state.scale_factor(), Some(1.0));
    assert_eq!(state.effective_mode(), Some(DisplayMode::Windowed));
    assert!(state.mode_request_honoured());
}

/// A loader's `keep_alive` is a turn of the window system that keeps what
/// the turn produced: the configure comes due, and it and an event that was
/// already waiting are delivered by the next pump, in order, once each.
#[test]
fn keep_alive_takes_a_turn_and_keeps_everything_for_the_next_pump() {
    let (mut shell, window) = shell_with_window();
    shell.inject(ShellEvent::CloseRequested { window });

    // The configure waits this many turns and comes due on the next one.
    for _ in 0..=DEFAULT_CONFIGURE_DELAY {
        shell.keep_alive();
    }
    assert!(
        shell.window_state(window).expect("state").is_configured(),
        "every turn the configure waits for was taken by keep_alive"
    );

    assert_eq!(
        drain(&mut shell),
        vec![
            ShellEvent::CloseRequested { window },
            ShellEvent::Resized {
                window,
                size: PhysicalSize::new(1280, 720),
                scale_factor: 1.0,
            },
        ],
        "nothing keep_alive saw was delivered or dropped"
    );
    assert_eq!(drain(&mut shell), Vec::new(), "and each arrived once");
}

#[test]
fn a_consumer_that_skips_the_wait_gets_a_clean_error_not_a_wrong_extent() {
    let (mut shell, window) = shell_with_window();

    // The failure mode this whole design exists to force.
    assert_eq!(
        create_swapchain(&shell.window_state(window).expect("state")),
        Err("window is not configured yet")
    );

    // And the surface handle *is* available meanwhile — only the extent is
    // pending. The target carries no size at all, which is the stronger
    // version of the same guarantee: there is no plausible-looking number
    // in it for a consumer to mistake for the size the window is about to
    // have.
    let target = shell.surface_target(window).expect("the handle exists");
    assert_eq!(target, SurfaceTarget::Offscreen);

    // The loop a consumer must write.
    let size = loop {
        shell.pump(&mut |_| {});
        if let Ok(size) = create_swapchain(&shell.window_state(window).expect("state")) {
            break size;
        }
    };
    assert_eq!(size, PhysicalSize::new(1280, 720));
    // Configuring the window did not change the target: a HAL surface made
    // from the pre-configure value is still describing the right object.
    assert_eq!(
        shell.surface_target(window).expect("target"),
        target,
        "the target is invariant under a configure"
    );
}

#[test]
fn the_configure_delay_is_a_knob() {
    let mut shell = HeadlessShell::new().with_configure_delay(3);
    let window = shell.create_window(&WindowDesc::default()).expect("window");
    for pump in 0..3 {
        assert_eq!(drain(&mut shell), Vec::new(), "pump {pump}");
        assert!(!shell.window_state(window).expect("state").is_configured());
    }
    assert_eq!(names(&drain(&mut shell)), ["Resized"]);
    assert!(shell.window_state(window).expect("state").is_configured());

    // Zero means "configured on the first pump", for tests about something
    // else.
    let mut shell = HeadlessShell::new().with_configure_delay(0);
    let window = shell.create_window(&WindowDesc::default()).expect("window");
    assert_eq!(names(&drain(&mut shell)), ["Resized"]);
    assert!(shell.window_state(window).expect("state").is_configured());

    shell.set_configure_delay(2);
    shell
        .set_mode(window, DisplayMode::Borderless { monitor: None })
        .expect("request");
    assert_eq!(drain(&mut shell), Vec::new());
    assert_eq!(drain(&mut shell), Vec::new());
    assert_eq!(names(&drain(&mut shell)), ["Resized"]);
}

#[test]
fn set_mode_is_a_request_whose_effect_arrives_later() {
    let (mut shell, window) = shell_with_configured_window();
    shell
        .set_mode(window, DisplayMode::Borderless { monitor: None })
        .expect("request");

    // The request is a fact; the effect is not.
    let state = shell.window_state(window).expect("state");
    assert_eq!(
        state.requested_mode,
        DisplayMode::Borderless { monitor: None }
    );
    assert_eq!(
        state.effective_mode(),
        Some(DisplayMode::Windowed),
        "still windowed until the window system says otherwise"
    );
    assert!(
        !state.mode_request_honoured(),
        "a UI toggle reading the request instead of the effect would lie here"
    );
    assert_eq!(state.size(), Some(PhysicalSize::new(1280, 720)));

    settle(&mut shell);
    let state = shell.window_state(window).expect("state");
    assert_eq!(
        state.effective_mode(),
        Some(DisplayMode::Borderless { monitor: None })
    );
    assert!(state.mode_request_honoured());
    assert_eq!(state.size(), Some(PhysicalSize::new(1920, 1080)));
}

#[test]
fn a_refused_mode_is_expressible_through_injection() {
    // What a compositor that says no looks like: the request stands, and
    // the configure that arrives says something else.
    let (mut shell, window) = shell_with_configured_window();
    shell
        .set_mode(window, DisplayMode::Borderless { monitor: None })
        .expect("request");
    // The compositor answers with a windowed configure instead.
    shell
        .resize(window, PhysicalSize::new(1280, 720))
        .expect("answer");
    let state = shell.window_state(window).expect("state");
    assert_eq!(state.effective_mode(), Some(DisplayMode::Windowed));
    assert!(!state.mode_request_honoured());
}

/// A reconfigured panel keeps its new descriptor and is configured at its
/// new size, reported by a `Resized` as its first size was; a change of
/// namespace or monitor, a window that is no panel, a descriptor a new
/// panel could not have and a stale handle are each refused, and a
/// refusal changes nothing.
#[test]
fn a_reconfigured_panel_is_configured_at_its_new_size() {
    let mut shell = HeadlessShell::new();
    let monitor = shell.monitors()[0].id;
    let bar = crate::PanelDesc {
        namespace: "bar",
        monitor: Some(monitor),
        anchor: crate::PanelAnchor::TOP | crate::PanelAnchor::LEFT | crate::PanelAnchor::RIGHT,
        reserve: crate::Reserve::OwnExtent,
        ..crate::PanelDesc::default()
    };
    let window = shell
        .create_window(&WindowDesc {
            size: LogicalSize::new(400.0, 30.0),
            role: crate::WindowRole::Panel(bar),
            ..WindowDesc::default()
        })
        .expect("a panel");
    settle(&mut shell);
    let scale = shell
        .window_state(window)
        .expect("live")
        .scale_factor()
        .expect("configured");

    let taller = crate::PanelDesc {
        layer: crate::PanelLayer::Overlay,
        margins: crate::Margins {
            top: 4.0,
            ..crate::Margins::default()
        },
        keyboard: crate::PanelKeyboard::OnDemand,
        ..bar
    };
    let size = LogicalSize::new(400.0, 50.0);
    shell.set_panel(window, size, &taller).expect("set_panel");
    assert_eq!(shell.panel(window).expect("live"), Some(taller));
    assert_eq!(
        shell.window_state(window).expect("live").size(),
        Some(LogicalSize::new(400.0, 30.0).to_physical(scale)),
        "a request: nothing changes before the window system answers"
    );
    let mut resized = Vec::new();
    for _ in 0..8 {
        resized.extend(
            drain(&mut shell)
                .into_iter()
                .filter_map(|event| match event {
                    ShellEvent::Resized {
                        window: of, size, ..
                    } if of == window => Some(size),
                    _ => None,
                }),
        );
    }
    assert_eq!(resized, [size.to_physical(scale)]);

    let refused = |shell: &mut HeadlessShell, panel: &crate::PanelDesc<'_>| match shell.set_panel(
        window,
        LogicalSize::new(1.0, 1.0),
        panel,
    ) {
        Err(ShellError::InvalidDescriptor(message)) => message,
        other => panic!("expected InvalidDescriptor, got {other:?}"),
    };
    let renamed = crate::PanelDesc {
        namespace: "dock",
        ..taller
    };
    assert!(refused(&mut shell, &renamed).contains("namespace"));
    let anywhere = crate::PanelDesc {
        monitor: None,
        ..taller
    };
    assert!(refused(&mut shell, &anywhere).contains("monitor"));
    let toplevel = shell
        .create_window(&WindowDesc::default())
        .expect("a toplevel");
    assert!(matches!(
        shell.set_panel(toplevel, size, &taller),
        Err(ShellError::InvalidDescriptor(message)) if message.contains("not a panel")
    ));
    let cornered = crate::PanelDesc {
        anchor: crate::PanelAnchor::TOP | crate::PanelAnchor::LEFT,
        ..taller
    };
    assert!(matches!(
        shell.set_panel(window, size, &cornered),
        Err(ShellError::Unsupported { .. })
    ));
    assert_eq!(
        shell.panel(window).expect("live"),
        Some(taller),
        "a refused descriptor is not recorded"
    );
    assert_eq!(shell.panel(toplevel).expect("live"), None);

    shell.destroy_window(window).expect("destroy");
    assert!(matches!(
        shell.set_panel(window, size, &taller),
        Err(ShellError::InvalidWindow { .. })
    ));
}

/// A repositioned popup is configured at its new size, as a window system
/// answers a move; a window that is not a popup is refused.
#[test]
fn a_repositioned_popup_is_configured_at_its_new_size() {
    let (mut shell, window) = shell_with_configured_window();
    let anchor = crate::LogicalRect::new(
        crate::LogicalPoint::new(10.0, 10.0),
        LogicalSize::new(100.0, 20.0),
    );
    let popup = shell
        .create_window(&WindowDesc {
            size: LogicalSize::new(200.0, 150.0),
            role: crate::WindowRole::Popup(crate::PopupDesc {
                parent: window,
                anchor,
                placement: crate::PopupPlacement::Below,
                input: crate::PopupInput::Pointer,
            }),
            ..WindowDesc::default()
        })
        .expect("a popup");
    settle(&mut shell);
    let scale = shell
        .window_state(popup)
        .expect("live")
        .scale_factor()
        .expect("configured");

    let moved = LogicalSize::new(240.0, 90.0);
    shell
        .reposition_popup(popup, anchor, moved)
        .expect("reposition");
    settle(&mut shell);
    assert_eq!(
        shell.window_state(popup).expect("live").size(),
        Some(moved.to_physical(scale))
    );
    assert!(matches!(
        shell.reposition_popup(window, anchor, moved),
        Err(ShellError::InvalidDescriptor(_))
    ));
}

/// Escape on a grabbing popup is delivered and then asks the popup to
/// close, once until answered; a popup that does not hold the keyboard
/// only hears the key.
#[test]
fn escape_on_a_grabbing_popup_is_delivered_then_asks_it_to_close() {
    let (mut shell, window) = shell_with_configured_window();
    let popup_of = |shell: &mut HeadlessShell, input| {
        shell
            .create_window(&WindowDesc {
                role: crate::WindowRole::Popup(crate::PopupDesc {
                    parent: window,
                    anchor: crate::LogicalRect::default(),
                    placement: crate::PopupPlacement::Below,
                    input,
                }),
                ..WindowDesc::default()
            })
            .expect("a popup")
    };
    let menu = popup_of(&mut shell, crate::PopupInput::Grab);
    let tooltip = popup_of(&mut shell, crate::PopupInput::Pointer);
    settle(&mut shell);
    let is_close = |event: &ShellEvent| matches!(event, ShellEvent::CloseRequested { .. });

    shell.key_press(menu, KeyCode::Escape).expect("press");
    let events = drain(&mut shell);
    assert!(
        matches!(
            events.as_slice(),
            [
                ShellEvent::Key {
                    key_code: Some(KeyCode::Escape),
                    ..
                },
                ShellEvent::CloseRequested { window: closed },
            ] if *closed == menu
        ),
        "the key, then the request: {events:?}"
    );
    // Unanswered, a second press and a repeat ask nothing more.
    shell.key_press(menu, KeyCode::Escape).expect("press");
    shell.key_repeat(menu, KeyCode::Escape).expect("repeat");
    assert!(!drain(&mut shell).iter().any(is_close));

    // Kept open — backing out of a submenu — the next press asks again.
    shell
        .reply_close_request(menu, CloseReply::Keep)
        .expect("keep");
    shell.key_release(menu, KeyCode::Escape).expect("release");
    shell.key_press(menu, KeyCode::Enter).expect("press");
    assert!(!drain(&mut shell).iter().any(is_close), "not these");
    shell.key_press(menu, KeyCode::Escape).expect("press");
    assert!(drain(&mut shell).iter().any(is_close));

    shell.key_press(tooltip, KeyCode::Escape).expect("press");
    shell.key_press(window, KeyCode::Escape).expect("press");
    assert!(!drain(&mut shell).iter().any(is_close));
}

#[test]
fn set_constraints_is_a_request_too() {
    let (mut shell, window) = shell_with_configured_window();
    let constraints = SizeConstraints::min(LogicalSize::new(1600.0, 900.0));
    shell.set_constraints(window, constraints).expect("request");

    let state = shell.window_state(window).expect("state");
    assert_eq!(state.requested_constraints, constraints);
    assert_eq!(
        state.size(),
        Some(PhysicalSize::new(1280, 720)),
        "the size only changes when the window system says so"
    );

    settle(&mut shell);
    assert_eq!(
        shell.window_state(window).expect("state").size(),
        Some(PhysicalSize::new(1600, 900))
    );
}

#[test]
fn constraints_do_not_cancel_a_mode_request_that_has_not_landed() {
    // Both are requests, and they are independent. Rebuilding the pending
    // configure from the *effective* configuration threw the mode away:
    // `requested_mode` stayed `Borderless`, `effective_mode` stayed
    // `Windowed`, and `mode_request_honoured` was false forever.
    let (mut shell, window) = shell_with_configured_window();
    shell
        .set_mode(window, DisplayMode::Borderless { monitor: None })
        .expect("mode request");
    shell
        .set_constraints(window, SizeConstraints::min(LogicalSize::new(320.0, 180.0)))
        .expect("constraint request");
    settle(&mut shell);

    let state = shell.window_state(window).expect("state");
    assert_eq!(
        state.effective_mode(),
        Some(DisplayMode::Borderless { monitor: None })
    );
    assert!(state.mode_request_honoured());
}

#[test]
fn a_borderless_window_reports_its_own_monitors_scale() {
    // The scale used to be hoisted from `monitors[0]` above the match, so a
    // borderless window on a HiDPI secondary monitor took that monitor's
    // *size* and the primary's *scale* — a swapchain sized for one and a UI
    // laid out for the other.
    let mut shell = HeadlessShell::new();
    let hidpi = shell.plug_monitor(MonitorInfo {
        id: MonitorId(0),
        name: "HEADLESS-2".to_string(),
        connector: None,
        bounds: PhysicalRect::new(1920, 0, 2560, 1440),
        work_area: PhysicalRect::new(1920, 0, 2560, 1440),
        scale_factor: 2.0,
        refresh_millihertz: 143_998,
        is_primary: false,
    });
    let window = shell
        .create_window(&WindowDesc {
            mode: DisplayMode::Borderless {
                monitor: Some(hidpi),
            },
            ..WindowDesc::default()
        })
        .expect("window");
    settle(&mut shell);

    let state = shell.window_state(window).expect("state");
    assert_eq!(state.size(), Some(PhysicalSize::new(2560, 1440)));
    assert_eq!(
        state.scale_factor(),
        Some(2.0),
        "the scale is the borderless monitor's, not the primary's"
    );
    // And `set_mode` onto the same monitor agrees, which is the pair that
    // used to disagree.
    let other = shell
        .create_window(&WindowDesc::default())
        .expect("second window");
    settle(&mut shell);
    shell
        .set_mode(
            other,
            DisplayMode::Borderless {
                monitor: Some(hidpi),
            },
        )
        .expect("request");
    settle(&mut shell);
    assert_eq!(
        shell.window_state(other).expect("state").scale_factor(),
        shell.window_state(window).expect("state").scale_factor()
    );
}

#[test]
fn constraints_set_before_the_first_configure_fold_into_it() {
    let mut shell = HeadlessShell::new();
    let window = shell.create_window(&WindowDesc::default()).expect("window");
    shell
        .set_constraints(
            window,
            SizeConstraints::NONE.with_aspect(AspectRatio::SQUARE),
        )
        .expect("request");
    settle(&mut shell);
    // One configure, already square — not a 1280x720 configure followed by
    // a correction.
    assert_eq!(
        shell.window_state(window).expect("state").size(),
        Some(PhysicalSize::new(720, 720))
    );
}

#[test]
fn creation_uses_the_requested_size_and_the_monitors_scale() {
    let mut shell = HeadlessShell::new();
    let window = shell
        .create_window(&WindowDesc {
            size: LogicalSize::new(800.0, 600.0),
            ..WindowDesc::default()
        })
        .expect("window");
    settle(&mut shell);
    assert_eq!(
        shell.window_state(window).expect("state").size(),
        Some(PhysicalSize::new(800, 600))
    );

    let mut shell = HeadlessShell::new().with_scale_factor(2.0);
    let window = shell
        .create_window(&WindowDesc {
            size: LogicalSize::new(640.0, 360.0),
            ..WindowDesc::default()
        })
        .expect("window");
    settle(&mut shell);
    let state = shell.window_state(window).expect("state");
    assert_eq!(state.size(), Some(PhysicalSize::new(1280, 720)));
    assert_eq!(state.scale_factor(), Some(2.0));
}

// ------------------------------------------------------------ compositor side

#[test]
fn scale_changes_preserve_logical_size_and_report_both_facts() {
    let (mut shell, window) = shell_with_configured_window();
    shell
        .change_scale_factor(window, 1.5)
        .expect("scale change");
    let events = drain(&mut shell);
    assert_eq!(
        events,
        vec![
            ShellEvent::ScaleFactorChanged {
                window,
                scale_factor: 1.5,
                size: PhysicalSize::new(1920, 1080),
            },
            // The resize the scale change implies, in the same order both
            // Linux backends report it.
            ShellEvent::Resized {
                window,
                size: PhysicalSize::new(1920, 1080),
                scale_factor: 1.5,
            },
        ]
    );
    // 1280x720 logical at 1.5 is 1920x1080 physical — the swapchain must be
    // recreated at the new size, which is the leak the DPI matrix test in
    // the windowing rules (`docs/backends.md`) is looking for.
    assert_eq!(
        shell.window_state(window).expect("state").size(),
        Some(PhysicalSize::new(1920, 1080))
    );
}

#[test]
fn a_scale_change_scheduled_by_a_mode_switch_arrives_before_the_resize() {
    let mut shell = HeadlessShell::new();
    let hidpi = shell.plug_monitor(MonitorInfo {
        id: MonitorId(0),
        name: "HEADLESS-2".to_string(),
        connector: None,
        bounds: PhysicalRect::new(1920, 0, 2560, 1440),
        work_area: PhysicalRect::new(1920, 0, 2560, 1440),
        scale_factor: 2.0,
        refresh_millihertz: 143_998,
        is_primary: false,
    });
    assert_eq!(hidpi, MonitorId(2), "ids are never reused");
    let window = shell.create_window(&WindowDesc::default()).expect("window");
    settle(&mut shell);

    shell
        .set_mode(
            window,
            DisplayMode::Borderless {
                monitor: Some(hidpi),
            },
        )
        .expect("request");
    assert_eq!(drain(&mut shell), Vec::new(), "still only a request");
    let events = drain(&mut shell);
    assert_eq!(names(&events), ["ScaleFactorChanged", "Resized"]);

    let state = shell.window_state(window).expect("state");
    assert_eq!(state.size(), Some(PhysicalSize::new(2560, 1440)));
    assert_eq!(state.scale_factor(), Some(2.0));
    assert!(state.effective_mode().expect("configured").is_borderless());
    // A mode change is the one event the seam says can invalidate a target.
    // Here it does not, because this backend's target names nothing that a
    // mode switch recreates — and, crucially, it does not encode the new
    // size either.
    assert_eq!(
        shell.surface_target(window).expect("target"),
        SurfaceTarget::Offscreen
    );

    assert!(matches!(
        shell.set_mode(
            window,
            DisplayMode::Borderless {
                monitor: Some(MonitorId(99)),
            },
        ),
        Err(ShellError::NoSuchMonitor(99))
    ));
}

#[test]
fn a_borderless_window_on_a_monitor_that_is_not_there_is_refused() {
    let mut shell = HeadlessShell::new();
    assert!(matches!(
        shell.create_window(&WindowDesc {
            mode: DisplayMode::Borderless {
                monitor: Some(MonitorId(99)),
            },
            ..WindowDesc::default()
        }),
        Err(ShellError::NoSuchMonitor(99))
    ));
}

#[test]
fn resizes_honour_constraints_and_inject_bypasses_them() {
    let (mut shell, window) = shell_with_configured_window();
    shell
        .set_constraints(
            window,
            SizeConstraints::min(LogicalSize::new(640.0, 360.0))
                .with_aspect(AspectRatio::WIDESCREEN),
        )
        .expect("request");
    settle(&mut shell);

    shell
        .resize(window, PhysicalSize::new(1000, 1000))
        .expect("resize");
    assert_eq!(
        drain(&mut shell),
        vec![ShellEvent::Resized {
            window,
            size: PhysicalSize::new(1000, 562),
            scale_factor: 1.0,
        }]
    );

    // A tiling window manager ignores every hint, and `inject` is how that
    // gets tested.
    shell.inject(ShellEvent::Resized {
        window,
        size: PhysicalSize::new(300, 900),
        scale_factor: 1.0,
    });
    assert_eq!(
        drain(&mut shell)[0],
        ShellEvent::Resized {
            window,
            size: PhysicalSize::new(300, 900),
            scale_factor: 1.0,
        }
    );
}

#[test]
fn a_compositor_configure_supersedes_a_pending_one() {
    let (mut shell, window) = shell_with_configured_window();
    shell
        .set_mode(window, DisplayMode::Borderless { monitor: None })
        .expect("request");
    // The compositor answers before the scheduled configure lands.
    shell
        .resize(window, PhysicalSize::new(640, 480))
        .expect("answer");
    assert_eq!(names(&drain(&mut shell)), ["Resized"]);
    assert_eq!(
        shell.window_state(window).expect("state").size(),
        Some(PhysicalSize::new(640, 480))
    );
    // And nothing else arrives later.
    assert_eq!(drain(&mut shell), Vec::new());
}

// ------------------------------------------------------------------- input

#[test]
fn timestamps_come_from_the_shells_clock_not_from_the_pump() {
    let (mut shell, window) = shell_with_configured_window();
    shell.set_time(Duration::from_secs(2));
    shell.key_press(window, KeyCode::Space).expect("press");
    shell.advance(Duration::from_millis(180));
    shell.key_release(window, KeyCode::Space).expect("release");

    let events = drain(&mut shell);
    let held = events[1]
        .time()
        .expect("input")
        .saturating_since(events[0].time().expect("input"));
    assert_eq!(held, Duration::from_millis(180));
    assert_eq!(events[0].time(), Some(EventTime::from_millis(2_000)));
}

/// A scheduled script runs at its pump, not before, and what it injects
/// is stamped with the clock as it stands then.
#[test]
fn a_scheduled_script_injects_at_its_pump_with_that_pumps_time() {
    let (mut shell, window) = shell_with_configured_window();
    shell.schedule(2, move |shell| {
        shell.key_press(window, KeyCode::Space).expect("press");
    });

    for pump in 0..2 {
        shell.advance(Duration::from_millis(16));
        assert_eq!(drain(&mut shell), Vec::new(), "pump {pump} came early");
    }
    shell.set_time(Duration::from_secs(3));
    let events = drain(&mut shell);
    assert_eq!(names(&events), ["Key"]);
    assert_eq!(events[0].time(), Some(EventTime::from_millis(3_000)));
    assert_eq!(drain(&mut shell), Vec::new(), "and it ran once");
}

/// Scripts due together run in the order scheduled; one a script
/// schedules at zero waits for the pump after.
#[test]
fn scheduled_scripts_run_in_order_and_a_nested_one_waits_a_pump() {
    let (mut shell, window) = shell_with_configured_window();
    shell.schedule(0, move |shell| {
        shell.key_press(window, KeyCode::KeyA).expect("press");
        shell.schedule(0, move |shell| {
            shell.key_press(window, KeyCode::KeyC).expect("press");
        });
    });
    shell.schedule(0, move |shell| {
        shell.key_press(window, KeyCode::KeyB).expect("press");
    });

    let keys = |events: Vec<ShellEvent>| -> Vec<Option<KeyCode>> {
        events
            .into_iter()
            .map(|event| match event {
                ShellEvent::Key { key_code, .. } => key_code,
                other => panic!("not a key: {other:?}"),
            })
            .collect()
    };
    assert_eq!(
        keys(drain(&mut shell)),
        [Some(KeyCode::KeyA), Some(KeyCode::KeyB)]
    );
    assert_eq!(keys(drain(&mut shell)), [Some(KeyCode::KeyC)]);
}

/// `keep_alive` is a turn for a script as for a configure: it runs
/// there, and the next pump delivers what it injected.
#[test]
fn keep_alive_runs_a_due_script_and_keeps_its_events() {
    let (mut shell, window) = shell_with_configured_window();
    shell.schedule(1, move |shell| {
        shell.key_press(window, KeyCode::Enter).expect("press");
    });
    shell.keep_alive();
    shell.keep_alive();
    assert_eq!(shell.pending_events(), 1, "the script ran in keep_alive");
    assert_eq!(names(&drain(&mut shell)), ["Key"]);
}

/// A wait while a script is scheduled returns at once: only a pump brings
/// the script closer, so sleeping would only delay it, and an untimed
/// wait with a waker out would never end.
#[test]
fn a_wait_does_not_sleep_while_a_script_is_scheduled() {
    let (mut shell, window) = shell_with_configured_window();
    shell.schedule(1, move |shell| {
        shell.key_press(window, KeyCode::Space).expect("press");
    });
    let start = std::time::Instant::now();
    shell.wait_events(Some(LONG_WAIT));
    assert!(
        start.elapsed() < LONG_WAIT / 2,
        "the wait slept {:?}",
        start.elapsed()
    );
}

#[test]
fn synthesized_key_fields_are_stable_and_plausible() {
    let (mut shell, window) = shell_with_configured_window();
    shell.set_modifiers(Modifiers::CTRL);
    shell.key_press(window, KeyCode::KeyS).expect("press");
    let events = drain(&mut shell);
    let ShellEvent::Key {
        scancode,
        key_code,
        keysym,
        modifiers,
        repeat,
        device,
        ..
    } = events[0].clone()
    else {
        panic!("wrong variant");
    };
    assert_eq!(key_code, Some(KeyCode::KeyS));
    assert_eq!(keysym, Keysym::from_char('s'));
    assert_eq!(modifiers, Modifiers::CTRL);
    assert!(!repeat);
    assert_eq!(device, VIRTUAL_DEVICE);
    assert!(scancode.0 >= 8, "evdev-shaped scancodes start at 8");
    assert_eq!(synthetic_keysym(KeyCode::Digit7), Keysym::from_char('7'));
    assert_eq!(synthetic_keysym(KeyCode::F5), Keysym(0xFFC2));
    assert_eq!(synthetic_keysym(KeyCode::Enter), Keysym(0xFF0D));
    assert_eq!(synthetic_keysym(KeyCode::Escape), Keysym(0xFF1B));
    assert_eq!(synthetic_keysym(KeyCode::ArrowLeft), Keysym(0xFF51));
    assert_eq!(synthetic_keysym(KeyCode::Slash), Keysym::from_char('/'));

    shell.key_repeat(window, KeyCode::KeyS).expect("repeat");
    let events = drain(&mut shell);
    let ShellEvent::Key { repeat, .. } = events[0] else {
        panic!("wrong variant");
    };
    assert!(repeat);
}

#[test]
fn a_locked_pointer_reports_no_absolute_position() {
    let (mut shell, window) = shell_with_configured_window();
    shell
        .set_pointer_mode(window, PointerMode::Locked)
        .expect("lock");
    shell
        .move_pointer(window, PhysicalPoint::new(10.0, 10.0), (3.0, -4.0))
        .expect("motion");
    let events = drain(&mut shell);
    let ShellEvent::PointerMotion { abs, raw_delta, .. } = events[0] else {
        panic!("wrong variant");
    };
    assert_eq!(abs, None);
    assert_eq!(raw_delta, Some((3.0, -4.0)));
}

#[test]
fn a_backend_without_raw_motion_reports_none() {
    let mut shell = HeadlessShell::new()
        .with_caps(ShellCaps::DESKTOP - ShellCaps::RAW_POINTER_MOTION)
        .with_configure_delay(0);
    let window = shell.create_window(&WindowDesc::default()).expect("window");
    drain(&mut shell);
    shell
        .move_pointer(window, PhysicalPoint::new(1.0, 2.0), (5.0, 5.0))
        .expect("motion");
    let events = drain(&mut shell);
    let ShellEvent::PointerMotion { abs, raw_delta, .. } = events[0] else {
        panic!("wrong variant");
    };
    assert_eq!(abs, Some(PhysicalPoint::new(1.0, 2.0)));
    assert_eq!(raw_delta, None, "no relative-motion source");
    assert!(!shell.caps().has_mouselook());
}

#[test]
fn pointer_focus_and_scroll_and_text_are_injectable() {
    let (mut shell, window) = shell_with_configured_window();
    shell
        .set_pointer_focus(window, true, Some(PhysicalPoint::new(1.0, 1.0)))
        .expect("enter");
    shell
        .scroll(window, ScrollDelta::Lines { x: 0.0, y: -1.0 }, None)
        .expect("scroll");
    shell
        .button(
            window,
            PointerButton::Left,
            ButtonState::Pressed,
            Some(PhysicalPoint::new(1.0, 1.0)),
        )
        .expect("click");
    shell.commit_text(window, "ありがとう").expect("text");
    shell
        .set_pointer_focus(window, false, Some(PhysicalPoint::new(1.0, 1.0)))
        .expect("leave");

    let events = drain(&mut shell);
    assert_eq!(
        names(&events),
        [
            "PointerFocus",
            "Wheel",
            "Button",
            "TextCommit",
            "PointerFocus"
        ]
    );
    let ShellEvent::PointerFocus {
        entered, position, ..
    } = &events[4]
    else {
        panic!("wrong variant");
    };
    assert!(!entered);
    assert_eq!(*position, None, "a leave has no position");
    assert!(events.iter().all(ShellEvent::is_input));
}

/// Two fingers script as two contacts, and a touchless shell has none.
///
/// The second half is the one worth having: a backend with the capability
/// clear is a platform where a finger *cannot arrive*, and a script that
/// could inject one anyway would let a test assert a game works on a
/// touchscreen the shell does not have.
#[test]
fn contacts_are_injectable_and_a_touchless_shell_refuses_them() {
    let (mut shell, window) = shell_with_configured_window();
    assert!(shell.caps().contains(ShellCaps::TOUCH));
    for (contact, phase, x) in [
        (1, TouchPhase::Began, 10.0),
        (2, TouchPhase::Began, 200.0),
        (2, TouchPhase::Moved, 220.0),
        (1, TouchPhase::Ended, 10.0),
        (2, TouchPhase::Cancelled, 220.0),
    ] {
        shell
            .touch(
                window,
                ContactId(contact),
                phase,
                PhysicalPoint::new(x, 5.0),
            )
            .expect("a contact");
    }
    let events = drain(&mut shell);
    assert_eq!(names(&events), ["Touch"; 5]);
    let seen: Vec<(ContactId, TouchPhase, f64)> = events
        .iter()
        .map(|event| {
            let ShellEvent::Touch {
                contact,
                phase,
                position,
                ..
            } = event
            else {
                panic!("wrong variant");
            };
            (*contact, *phase, position.x)
        })
        .collect();
    assert_eq!(
        seen,
        vec![
            (ContactId(1), TouchPhase::Began, 10.0),
            (ContactId(2), TouchPhase::Began, 200.0),
            (ContactId(2), TouchPhase::Moved, 220.0),
            (ContactId(1), TouchPhase::Ended, 10.0),
            (ContactId(2), TouchPhase::Cancelled, 220.0),
        ]
    );
    assert!(events.iter().all(ShellEvent::is_input));

    let mut touchless = HeadlessShell::new()
        .with_caps(ShellCaps::DESKTOP - ShellCaps::TOUCH)
        .with_configure_delay(0);
    let window = touchless
        .create_window(&WindowDesc::default())
        .expect("window");
    drain(&mut touchless);
    assert!(matches!(
        touchless.touch(
            window,
            ContactId(1),
            TouchPhase::Began,
            PhysicalPoint::ORIGIN
        ),
        Err(ShellError::Unsupported { .. })
    ));
    assert!(drain(&mut touchless).is_empty(), "and queued nothing");
}

#[test]
fn warping_produces_motion_like_every_platform_that_has_it() {
    let (mut shell, window) = shell_with_configured_window();
    shell
        .warp_pointer(window, PhysicalPoint::new(320.0, 180.0))
        .expect("warp");
    let events = drain(&mut shell);
    let ShellEvent::PointerMotion { abs, raw_delta, .. } = events[0] else {
        panic!("wrong variant");
    };
    assert_eq!(abs, Some(PhysicalPoint::new(320.0, 180.0)));
    assert_eq!(raw_delta, None, "a warp is not physical motion");
}

// ------------------------------------------------------------- lifecycle

#[test]
fn capabilities_gate_the_operations_that_need_them() {
    let mut shell = HeadlessShell::new().with_caps(ShellCaps::empty());
    let window = shell.create_window(&WindowDesc::default()).expect("window");

    assert!(matches!(
        shell.warp_pointer(window, PhysicalPoint::ORIGIN),
        Err(ShellError::Unsupported { .. })
    ));
    assert!(matches!(
        shell.set_pointer_mode(window, PointerMode::Locked),
        Err(ShellError::Unsupported { .. })
    ));
    assert!(matches!(
        shell.clipboard_request(window, MimeType::TextUtf8),
        Err(ShellError::Unsupported { .. })
    ));
    // Free needs no capability, so it always works.
    shell
        .set_pointer_mode(window, PointerMode::Free)
        .expect("Free is always available");
    // And a second window is refused without MULTI_WINDOW.
    assert!(matches!(
        shell.create_window(&WindowDesc::default()),
        Err(ShellError::Unsupported { .. })
    ));
}

#[test]
fn stale_handles_fail_cleanly_on_every_accessor() {
    let (mut shell, window) = shell_with_configured_window();
    shell.destroy_window(window).expect("destroy");
    assert_eq!(
        drain(&mut shell),
        vec![ShellEvent::WindowDestroyed { window }]
    );

    assert!(matches!(
        shell.window_state(window),
        Err(ShellError::InvalidWindow { .. })
    ));
    assert!(matches!(
        shell.surface_target(window),
        Err(ShellError::InvalidWindow { .. })
    ));
    assert!(matches!(
        shell.resize(window, PhysicalSize::new(1, 1)),
        Err(ShellError::InvalidWindow { .. })
    ));
    assert!(matches!(
        shell.set_title(window, "gone"),
        Err(ShellError::InvalidWindow { .. })
    ));
    assert!(matches!(
        shell.destroy_window(window),
        Err(ShellError::InvalidWindow { .. })
    ));
    assert!(matches!(
        shell.key_press(window, KeyCode::KeyA),
        Err(ShellError::InvalidWindow { .. })
    ));
}

#[test]
fn destroying_a_window_cancels_its_pending_configure() {
    // The bug a naive delayed-configure implementation has: an event for a
    // window that no longer exists.
    let (mut shell, window) = shell_with_window();
    shell.destroy_window(window).expect("destroy");
    assert_eq!(names(&drain(&mut shell)), ["WindowDestroyed"]);
    assert_eq!(drain(&mut shell), Vec::new());
    assert_eq!(drain(&mut shell), Vec::new());
}

#[test]
fn close_requests_are_questions() {
    let (mut shell, window) = shell_with_configured_window();
    assert!(matches!(
        shell.reply_close_request(window, CloseReply::Close),
        Err(ShellError::NoPendingCloseRequest { .. })
    ));

    shell.request_close(window).expect("request");
    assert!(shell.window_state(window).expect("state").close_pending);
    shell
        .reply_close_request(window, CloseReply::Keep)
        .expect("keep");
    assert!(!shell.window_state(window).expect("state").close_pending);
    assert!(shell.window_state(window).is_ok(), "still open");

    shell.request_close(window).expect("request again");
    shell
        .reply_close_request(window, CloseReply::Close)
        .expect("close");
    assert!(matches!(
        shell.window_state(window),
        Err(ShellError::InvalidWindow { .. })
    ));
}

#[test]
fn monitor_hotplug_reports_a_change_and_keeps_ids_unique() {
    let mut shell = HeadlessShell::new();
    let extra = shell.plug_monitor(MonitorInfo {
        id: MonitorId(0),
        name: "HEADLESS-2".to_string(),
        connector: None,
        bounds: PhysicalRect::new(1920, 0, 1920, 1080),
        work_area: PhysicalRect::new(1920, 0, 1920, 1080),
        scale_factor: 1.0,
        refresh_millihertz: 60_000,
        is_primary: false,
    });
    assert_eq!(shell.monitors().len(), 2);
    assert_eq!(drain(&mut shell), vec![ShellEvent::MonitorsChanged]);

    shell.unplug_monitor(extra).expect("unplug");
    assert_eq!(shell.monitors().len(), 1);
    assert_eq!(
        drain(&mut shell),
        vec![
            ShellEvent::MonitorRemoved { monitor: extra },
            ShellEvent::MonitorsChanged
        ]
    );
    assert!(matches!(
        shell.unplug_monitor(extra),
        Err(ShellError::NoSuchMonitor(_))
    ));
    assert_eq!(
        shell.monitor(MonitorId(1)).map(|m| m.name.as_str()),
        Some("HEADLESS-1")
    );
    assert!(shell.monitor(extra).is_none());
}

#[test]
fn unplugging_a_monitor_asks_its_panels_and_only_its_panels_to_close() {
    let mut shell = HeadlessShell::new();
    let second = shell.plug_monitor(MonitorInfo {
        id: MonitorId(0),
        name: "HEADLESS-2".to_string(),
        connector: None,
        bounds: PhysicalRect::new(1920, 0, 1920, 1080),
        work_area: PhysicalRect::new(1920, 0, 1920, 1080),
        scale_factor: 1.0,
        refresh_millihertz: 60_000,
        is_primary: false,
    });
    let first = shell.monitors()[0].id;
    let panel_on = |shell: &mut HeadlessShell, monitor| {
        shell
            .create_window(&WindowDesc {
                role: crate::WindowRole::Panel(crate::PanelDesc {
                    monitor,
                    ..crate::PanelDesc::default()
                }),
                ..WindowDesc::default()
            })
            .expect("panel")
    };
    let doomed = panel_on(&mut shell, Some(second));
    let already_asked = panel_on(&mut shell, Some(second));
    let elsewhere = panel_on(&mut shell, Some(first));
    let anywhere = panel_on(&mut shell, None);
    let toplevel = shell.create_window(&WindowDesc::default()).expect("window");
    shell.request_close(already_asked).expect("close");
    settle(&mut shell);
    drain(&mut shell);

    shell.unplug_monitor(second).expect("unplug");
    assert_eq!(
        drain(&mut shell),
        vec![
            ShellEvent::MonitorRemoved { monitor: second },
            ShellEvent::CloseRequested { window: doomed },
            ShellEvent::MonitorsChanged,
        ]
    );
    for window in [elsewhere, anywhere, toplevel] {
        assert!(!shell.window_state(window).expect("open").close_pending);
    }
}

#[test]
fn drops_require_both_the_capability_and_the_opt_in() {
    let mut shell = HeadlessShell::new();
    let plain = shell.create_window(&WindowDesc::default()).expect("window");
    assert!(matches!(
        shell.drop_file(plain, "/tmp/a.gltf", None),
        Err(ShellError::Unsupported { .. })
    ));

    let dropper = shell
        .create_window(&WindowDesc {
            accept_drops: true,
            ..WindowDesc::default()
        })
        .expect("window");
    settle(&mut shell);
    shell
        .drop_file(dropper, "/tmp/a.gltf", Some(PhysicalPoint::new(4.0, 5.0)))
        .expect("drop");
    assert_eq!(names(&drain(&mut shell))[0], "DroppedFile");
}

#[test]
fn a_sink_that_queues_more_events_does_not_spin_the_pump() {
    let (mut shell, window) = shell_with_configured_window();
    shell.inject(ShellEvent::MonitorsChanged);
    let mut extra = Vec::new();
    shell.pump(&mut |event| extra.push(event));
    assert_eq!(extra.len(), 1);
    shell.inject(ShellEvent::CloseRequested { window });
    assert_eq!(shell.pending_events(), 1);
}

#[test]
fn accessors_that_no_real_backend_can_provide_are_headless_only() {
    let (mut shell, window) = shell_with_configured_window();
    shell.set_title(window, "renamed").expect("title");
    assert_eq!(shell.title(window).expect("title"), "renamed");
    shell.set_cursor(window, None).expect("hide");
    assert_eq!(shell.cursor(window).expect("cursor"), None);
    shell
        .set_cursor(window, Some(CursorIcon::Crosshair))
        .expect("shape");
    assert_eq!(
        shell.cursor(window).expect("cursor"),
        Some(CursorIcon::Crosshair)
    );
    shell.set_visible(window, false).expect("hide window");
    assert!(!shell.window_state(window).expect("state").visible);
}

#[test]
fn an_input_region_is_recorded_replaced_and_given_back() {
    let (mut shell, window) = shell_with_configured_window();
    assert_eq!(shell.input_region(window).expect("region"), None);
    let panel = PhysicalRect::new(0, 0, 400, 300).rounded(12);
    shell
        .set_input_region(window, Some(&panel))
        .expect("a region");
    assert_eq!(
        shell.input_region(window).expect("region"),
        Some(panel.as_slice())
    );
    shell.set_input_region(window, Some(&[])).expect("nothing");
    assert_eq!(shell.input_region(window).expect("region"), Some(&[][..]));
    shell.set_input_region(window, None).expect("whole window");
    assert_eq!(shell.input_region(window).expect("region"), None);
    shell.destroy_window(window).expect("destroy");
    assert!(matches!(
        shell.set_input_region(window, None),
        Err(ShellError::InvalidWindow { .. })
    ));
    assert!(shell.input_region(window).is_err());
}

#[test]
fn an_idle_inhibit_is_recorded_and_ends_with_its_window() {
    let (mut shell, window) = shell_with_configured_window();
    assert!(!shell.idle_inhibited(window).expect("live"));
    shell.set_idle_inhibit(window, true).expect("inhibit");
    shell.set_idle_inhibit(window, true).expect("asking twice");
    assert!(shell.idle_inhibited(window).expect("live"));
    shell.set_idle_inhibit(window, false).expect("stop");
    assert!(!shell.idle_inhibited(window).expect("live"));
    shell.set_idle_inhibit(window, true).expect("inhibit again");
    shell.destroy_window(window).expect("destroy");
    assert!(matches!(
        shell.set_idle_inhibit(window, false),
        Err(ShellError::InvalidWindow { .. })
    ));
    assert!(shell.idle_inhibited(window).is_err());
}

#[test]
fn an_idle_inhibit_is_refused_without_the_capability() {
    let mut shell = HeadlessShell::new().with_caps(ShellCaps::DESKTOP - ShellCaps::IDLE_INHIBIT);
    let window = shell.create_window(&WindowDesc::default()).expect("window");
    assert!(matches!(
        shell.set_idle_inhibit(window, true),
        Err(ShellError::Unsupported {
            backend: ShellBackend::Headless,
            ..
        })
    ));
    assert!(!shell.idle_inhibited(window).expect("live"));
}

fn url(text: &str) -> WebUrl {
    WebUrl::parse(text).expect("a web URL")
}

#[test]
fn an_opened_url_is_recorded_in_order() {
    let (mut shell, window) = shell_with_configured_window();
    let other = shell.create_window(&WindowDesc::default()).expect("window");
    assert!(shell.opened_urls().is_empty());
    let store = url("https://store.example/app/1");
    let privacy = url("HTTPS://EXAMPLE.COM/privacy");
    shell.open_url(window, &store).expect("store page");
    shell.open_url(other, &privacy).expect("privacy policy");
    shell
        .open_url(window, &store)
        .expect("asking twice opens twice");
    assert_eq!(
        shell.opened_urls(),
        [
            (window, store.clone()),
            (other, privacy),
            (window, store.clone())
        ]
    );
    shell.destroy_window(window).expect("destroy");
    assert!(matches!(
        shell.open_url(window, &store),
        Err(ShellError::InvalidWindow { .. })
    ));
    assert_eq!(
        shell.opened_urls().len(),
        3,
        "the history outlives the window"
    );
}

#[test]
fn opening_a_url_is_refused_without_the_capability() {
    let mut shell = HeadlessShell::new().with_caps(ShellCaps::DESKTOP - ShellCaps::OPEN_URL);
    let window = shell.create_window(&WindowDesc::default()).expect("window");
    assert!(matches!(
        shell.open_url(window, &url("https://example.com/")),
        Err(ShellError::Unsupported {
            backend: ShellBackend::Headless,
            ..
        })
    ));
    assert!(shell.opened_urls().is_empty());
}

fn frames_for(events: &[ShellEvent], window: WindowId) -> usize {
    events
        .iter()
        .filter(|event| matches!(event, ShellEvent::FrameReady { window: w } if *w == window))
        .count()
}

#[test]
fn requests_for_a_frame_share_one_answer_at_the_next_pump() {
    let (mut shell, window) = shell_with_configured_window();
    assert!(!shell.frame_requested(window).expect("live"));
    shell.request_frame(window).expect("a frame");
    shell.request_frame(window).expect("the same frame");
    assert!(shell.frame_requested(window).expect("live"));
    let events = drain(&mut shell);
    assert_eq!(frames_for(&events, window), 1, "{:?}", names(&events));
    assert!(!shell.frame_requested(window).expect("live"));
    assert_eq!(
        frames_for(&drain(&mut shell), window),
        0,
        "nothing asked again"
    );
    shell.request_frame(window).expect("the next frame");
    assert_eq!(frames_for(&drain(&mut shell), window), 1);
}

#[test]
fn the_present_hook_records_the_presents_that_went_through() {
    let (shell, window) = shell_with_configured_window();
    let hook = shell
        .present_hook(window)
        .expect("live")
        .expect("headless hands out a hook");
    assert_eq!(shell.last_presented(window).expect("live"), None);

    hook.will_present(PhysicalSize::new(320, 240));
    assert_eq!(
        shell.last_presented(window).expect("live"),
        None,
        "announced, not yet presented"
    );
    hook.presented();
    assert_eq!(
        shell.last_presented(window).expect("live"),
        Some(PhysicalSize::new(320, 240))
    );

    // A present that failed is announced and never confirmed, and leaves
    // the last one that went through.
    hook.will_present(PhysicalSize::new(100, 50));
    assert_eq!(
        shell.last_presented(window).expect("live"),
        Some(PhysicalSize::new(320, 240))
    );
    hook.will_present(PhysicalSize::new(200, 150));
    hook.presented();
    assert_eq!(
        shell.last_presented(window).expect("live"),
        Some(PhysicalSize::new(200, 150)),
        "the failed present's announcement was replaced, not confirmed"
    );
}

#[test]
fn the_present_hook_counts_the_presents_that_failed() {
    let (shell, window) = shell_with_configured_window();
    let hook = shell
        .present_hook(window)
        .expect("live")
        .expect("headless hands out a hook");
    hook.present_failed();
    assert_eq!(
        shell.failed_presents(window).expect("live"),
        0,
        "nothing was announced, so nothing failed"
    );
    hook.will_present(PhysicalSize::new(320, 240));
    hook.present_failed();
    assert_eq!(shell.failed_presents(window).expect("live"), 1);
    hook.presented();
    assert_eq!(
        shell.last_presented(window).expect("live"),
        None,
        "the failed present's announcement is not confirmed afterwards"
    );
}

#[test]
fn a_stale_window_has_no_present_hook() {
    let (mut shell, window) = shell_with_configured_window();
    shell.destroy_window(window).expect("destroy");
    assert!(matches!(
        shell.present_hook(window),
        Err(ShellError::InvalidWindow { .. })
    ));
}

#[test]
fn a_window_destroyed_with_a_frame_requested_is_not_answered() {
    let (mut shell, doomed) = shell_with_configured_window();
    let kept = shell
        .create_window(&WindowDesc::default())
        .expect("a second window");
    settle(&mut shell);
    shell.request_frame(doomed).expect("a frame");
    shell.request_frame(kept).expect("a frame");
    shell.destroy_window(doomed).expect("destroy");
    let events = drain(&mut shell);
    assert_eq!(frames_for(&events, doomed), 0, "{:?}", names(&events));
    assert_eq!(frames_for(&events, kept), 1, "the other window still asked");
    assert!(matches!(
        shell.request_frame(doomed),
        Err(ShellError::InvalidWindow { .. })
    ));
    assert!(shell.frame_requested(doomed).is_err());
}

#[test]
fn a_wait_does_not_sleep_through_a_frame_that_is_due() {
    let (mut shell, window) = shell_with_configured_window();
    shell.request_frame(window).expect("a frame");
    let start = std::time::Instant::now();
    shell.wait_events(Some(LONG_WAIT));
    assert!(
        start.elapsed() < LONG_WAIT / 2,
        "slept {:?} with a frame due",
        start.elapsed()
    );
    assert_eq!(frames_for(&drain(&mut shell), window), 1);
}

#[test]
fn an_output_that_is_off_holds_frame_requests_until_it_is_on() {
    let (mut shell, window) = shell_with_configured_window();
    shell.set_outputs_powered(false);
    shell.request_frame(window).expect("a frame");
    assert_eq!(frames_for(&drain(&mut shell), window), 0, "held");
    assert!(shell.frame_requested(window).expect("live"), "still owed");

    let wait = Duration::from_millis(20);
    let start = std::time::Instant::now();
    shell.wait_events(Some(wait));
    assert!(
        start.elapsed() >= wait,
        "a held request cut the wait short after {:?}",
        start.elapsed()
    );

    shell.set_outputs_powered(true);
    assert_eq!(
        frames_for(&drain(&mut shell), window),
        1,
        "answered once on"
    );
    assert!(!shell.frame_requested(window).expect("live"));
}

#[test]
fn waiting_is_observable_and_focus_transitions_are_events() {
    let (mut shell, window) = shell_with_configured_window();
    assert_eq!(shell.wait_count(), 0);
    shell.wait_events(Some(Duration::from_millis(5)));
    shell.wait_events(None);
    assert_eq!(shell.wait_count(), 2);

    shell.set_focus(window, true).expect("focus");
    assert!(shell.window_state(window).expect("state").focused);
    shell.set_focus(window, false).expect("unfocus");
    assert_eq!(names(&drain(&mut shell)), ["Focus", "Focus"]);
}

// ----------------------------------------------------------------- waker

/// Longer than any of these tests should take: a wait that runs this long
/// was not woken.
const LONG_WAIT: Duration = Duration::from_secs(60);
/// How long the waking thread lets the wait settle before it rings.
const RING_AFTER: Duration = Duration::from_millis(50);

/// Rings `waker` from another thread after [`RING_AFTER`].
fn ring_later(waker: ShellWaker) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        std::thread::sleep(RING_AFTER);
        waker.wake();
    })
}

#[test]
fn a_wake_from_another_thread_ends_a_long_wait() {
    let mut shell = HeadlessShell::new();
    let ringer = ring_later(shell.waker().expect("headless has a waker"));
    let start = std::time::Instant::now();
    shell.wait_events(Some(LONG_WAIT));
    let slept = start.elapsed();
    ringer.join().expect("the ringer");
    assert!(slept < LONG_WAIT / 2, "the wait ran {slept:?}");
}

#[test]
fn a_wake_before_the_wait_ends_it_at_once_and_wakes_coalesce() {
    let mut shell = HeadlessShell::new();
    let waker = shell.waker().expect("headless has a waker");
    for _ in 0..3 {
        waker.wake();
    }
    let start = std::time::Instant::now();
    shell.wait_events(Some(LONG_WAIT));
    assert!(
        start.elapsed() < LONG_WAIT / 2,
        "a rung bell must end the wait"
    );

    // Three rings were one: the next wait sleeps out its timeout.
    let timeout = Duration::from_millis(100);
    let start = std::time::Instant::now();
    shell.wait_events(Some(timeout));
    assert!(
        start.elapsed() >= timeout / 2,
        "the bell was cleared, so this wait must sleep, but it took {:?}",
        start.elapsed()
    );
}

#[test]
fn with_a_waker_out_an_untimed_wait_sleeps_until_it_rings() {
    let mut shell = HeadlessShell::new();
    let ringer = ring_later(shell.waker().expect("headless has a waker"));
    let start = std::time::Instant::now();
    shell.wait_events(None);
    let slept = start.elapsed();
    ringer.join().expect("the ringer");
    assert!(
        slept >= RING_AFTER / 2,
        "an untimed wait returned after {slept:?}, before anything rang"
    );
}

// ------------------------------------------------------------- clipboard

#[test]
fn the_clipboard_round_trips_through_an_event() {
    let (mut shell, window) = shell_with_configured_window();
    shell
        .clipboard_offer(
            window,
            &[
                ClipboardOffer::text("node"),
                ClipboardOffer::ron("(kind:\"node\")"),
            ],
        )
        .expect("offer");
    assert_eq!(
        shell.clipboard_bytes(MimeType::TextUtf8),
        Some(&b"node"[..])
    );

    let request = shell
        .clipboard_request(window, MimeType::CrcblRon)
        .expect("request");
    assert_eq!(
        drain(&mut shell)[0],
        ShellEvent::ClipboardData {
            window,
            request,
            mime: ReceivedMime::from(MimeType::CrcblRon),
            content: ClipboardContent::Bytes(b"(kind:\"node\")".to_vec()),
        }
    );

    // A format nobody offered comes back `Empty` — an answer, and a
    // different one from "the read failed".
    let request = shell
        .clipboard_request(window, MimeType::UriList)
        .expect("request");
    assert_eq!(
        drain(&mut shell)[0],
        ShellEvent::ClipboardData {
            window,
            request,
            mime: ReceivedMime::from(MimeType::UriList),
            content: ClipboardContent::Empty,
        }
    );

    // A published payload of zero bytes is a *successful* read of nothing,
    // which the old `Option<Vec<u8>>` shape could not say.
    shell
        .clipboard_offer(window, &[ClipboardOffer::text("")])
        .expect("offer");
    let request = shell
        .clipboard_request(window, MimeType::TextUtf8)
        .expect("request");
    assert_eq!(
        drain(&mut shell)[0],
        ShellEvent::ClipboardData {
            window,
            request,
            mime: ReceivedMime::from(MimeType::TextUtf8),
            content: ClipboardContent::Bytes(Vec::new()),
        }
    );
}

#[test]
fn a_read_taken_while_the_clipboard_is_unreadable_is_held_not_answered_empty() {
    // The Wayland focus gate, modelled. A consumer written only against a
    // clipboard that answers instantly cannot tell "empty" from "I have
    // not looked yet" — which is exactly what the seam's obligation 5
    // exists to stop backends doing, and what this shell can now reproduce
    // with no compositor in the room.
    let (mut shell, window) = shell_with_configured_window();
    shell
        .clipboard_offer(window, &[ClipboardOffer::text("published")])
        .expect("offer");
    shell.set_clipboard_readable(false);
    assert!(!shell.clipboard_readable(window));

    let request = shell
        .clipboard_request(window, MimeType::TextUtf8)
        .expect("a read is accepted even when it cannot be answered yet");
    assert_eq!(shell.held_clipboard_reads(), 1);
    assert!(
        drain(&mut shell).is_empty(),
        "a held read produces no event at all — least of all an empty one"
    );

    // Focus arrives. The *same* request answers; the caller asked once.
    shell.set_clipboard_readable(true);
    let events = drain(&mut shell);
    assert_eq!(events.len(), 1);
    assert_eq!(
        events[0],
        ShellEvent::ClipboardData {
            window,
            request,
            mime: ReceivedMime::from(MimeType::TextUtf8),
            content: ClipboardContent::Bytes(b"published".to_vec()),
        }
    );
    assert_eq!(shell.held_clipboard_reads(), 0);
}

#[test]
fn a_read_that_never_becomes_answerable_ends_as_unavailable() {
    // Obligation 4: every accepted request is answered, within a bounded
    // time. A request that stayed outstanding forever is a UI stuck on
    // "pasting…" that no consumer can detect.
    let (mut shell, window) = shell_with_configured_window();
    shell
        .clipboard_offer(window, &[ClipboardOffer::text("unreachable")])
        .expect("offer");
    shell.set_clipboard_readable(false);
    shell.clipboard_deadline(2);

    let request = shell
        .clipboard_request(window, MimeType::TextUtf8)
        .expect("request");
    assert!(drain(&mut shell).is_empty(), "pump 1: still held");
    assert!(drain(&mut shell).is_empty(), "pump 2: still held");
    let events = drain(&mut shell);
    assert_eq!(
        events[0],
        ShellEvent::ClipboardData {
            window,
            request,
            mime: ReceivedMime::from(MimeType::TextUtf8),
            // Not `Empty`: there is something on the clipboard, and this
            // shell simply could not get at it.
            content: ClipboardContent::Unavailable,
        }
    );
    assert_eq!(shell.held_clipboard_reads(), 0);
}

#[test]
fn a_peer_that_holds_the_clipboard_and_never_delivers_is_unavailable() {
    // The other failure with no protocol event behind it: on Wayland the
    // transfer is a pipe another application writes, and an application
    // that takes the descriptor and hangs produces exactly this.
    let (mut shell, window) = shell_with_configured_window();
    shell.set_foreign_clipboard(vec![(
        ReceivedMime::new("text/plain"),
        b"never sent".to_vec(),
    )]);
    shell.set_clipboard_stalled(true);
    shell.clipboard_deadline(1);
    assert!(
        !shell.clipboard_readable(window),
        "a clipboard whose owner will not answer is not readable"
    );

    let request = shell
        .clipboard_request(window, MimeType::TextUtf8)
        .expect("request");
    assert!(drain(&mut shell).is_empty());
    let events = drain(&mut shell);
    let ShellEvent::ClipboardData {
        request: answered,
        content,
        ..
    } = &events[0]
    else {
        panic!("wrong variant");
    };
    assert_eq!(*answered, request);
    assert_eq!(*content, ClipboardContent::Unavailable);

    // The peer wakes up; a fresh read now succeeds.
    shell.set_clipboard_stalled(false);
    let request = shell
        .clipboard_request(window, MimeType::TextUtf8)
        .expect("request");
    assert_eq!(
        drain(&mut shell)[0],
        ShellEvent::ClipboardData {
            window,
            request,
            mime: ReceivedMime::new("text/plain"),
            content: ClipboardContent::Bytes(b"never sent".to_vec()),
        }
    );
}

#[test]
fn claiming_the_clipboard_can_require_a_user_interaction() {
    // Wayland's `set_selection` serial and the browser's user-gesture gate,
    // modelled as one thing — because they are one thing: a background
    // process must not be able to take the clipboard.
    let (mut shell, window) = shell_with_configured_window();
    shell.require_user_interaction(true);

    let refused = shell.clipboard_offer(window, &[ClipboardOffer::text("stolen")]);
    assert!(
        matches!(
            refused,
            Err(ShellError::NeedsUserInteraction {
                backend: ShellBackend::Headless,
                ..
            })
        ),
        "{refused:?}"
    );
    assert!(
        shell.clipboard_bytes(MimeType::TextUtf8).is_none(),
        "a refused claim must not have taken the clipboard anyway"
    );

    // The copy the user actually asked for. Any injected input counts, as
    // any real input serial would.
    shell.key_press(window, KeyCode::KeyC).expect("key");
    shell
        .clipboard_offer(window, &[ClipboardOffer::text("copied")])
        .expect("with a serial in hand, the claim goes through");
    assert_eq!(
        shell.clipboard_bytes(MimeType::TextUtf8),
        Some(&b"copied"[..])
    );

    // And the permission goes stale, exactly as a serial does.
    shell.clear_user_interaction();
    assert!(matches!(
        shell.clipboard_offer(window, &[ClipboardOffer::text("later")]),
        Err(ShellError::NeedsUserInteraction { .. })
    ));
}

#[test]
fn a_held_read_for_a_destroyed_window_is_dropped_rather_than_answered() {
    // Obligation 1 outranks obligation 4: an answer naming a window that no
    // longer exists is a stale handle in a consumer's hands.
    let (mut shell, window) = shell_with_configured_window();
    shell.set_clipboard_readable(false);
    let _request = shell
        .clipboard_request(window, MimeType::TextUtf8)
        .expect("request");
    assert_eq!(shell.held_clipboard_reads(), 1);

    shell.destroy_window(window).expect("destroy");
    let events = drain(&mut shell);
    assert_eq!(shell.held_clipboard_reads(), 0);
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, ShellEvent::ClipboardData { .. })),
        "no clipboard answer may name a destroyed window: {events:?}"
    );
}

#[test]
fn a_paste_from_a_foreign_application_keeps_the_foreign_spelling() {
    let (mut shell, window) = shell_with_configured_window();
    shell.set_foreign_clipboard(vec![
        // Exactly what a GTK application offers, and a string no
        // `&'static str` in this crate could have held.
        (ReceivedMime::new("text/plain"), b"from gedit".to_vec()),
        (
            ReceivedMime::new("application/vnd.some-editor.scene+json"),
            b"{}".to_vec(),
        ),
    ]);

    // Asking for our canonical spelling still finds it …
    let request = shell
        .clipboard_request(window, MimeType::TextUtf8)
        .expect("request");
    let events = drain(&mut shell);
    let ShellEvent::ClipboardData {
        request: answered,
        mime,
        content,
        ..
    } = &events[0]
    else {
        panic!("wrong variant");
    };
    assert_eq!(*answered, request);
    assert_eq!(content.bytes(), Some(&b"from gedit"[..]));
    // … and the answer reports what the peer actually called it.
    assert_eq!(mime.as_str(), "text/plain");
    assert!(mime.matches(MimeType::TextUtf8));
    assert_ne!(*mime, ReceivedMime::from(MimeType::TextUtf8));

    // A format the engine has no name for is still reachable and still
    // reported verbatim.
    assert_eq!(
        shell.clipboard_bytes(MimeType::Other("application/vnd.some-editor.scene+json")),
        Some(&b"{}"[..])
    );
}

// ------------------------------------------------------------------ panics

#[test]
#[should_panic(expected = "a shell needs at least one monitor")]
fn a_shell_with_no_monitors_is_rejected() {
    let _ = HeadlessShell::new().with_monitors(Vec::new());
}

#[test]
#[should_panic(expected = "a text commit is never empty")]
fn an_empty_text_commit_is_rejected() {
    let (mut shell, window) = shell_with_configured_window();
    let _ = shell.commit_text(window, "");
}
