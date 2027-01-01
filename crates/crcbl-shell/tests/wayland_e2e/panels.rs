//! Layer-shell panels, the tiles they displace and activation tokens.

use std::time::{
    Duration,
    Instant,
};

use crcbl_shell::wayland_test_support::VirtualInput;
use crcbl_shell::{
    ButtonState,
    CloseReply,
    DisplayMode,
    LogicalSize,
    Margins,
    PanelAnchor,
    PanelDesc,
    PanelKeyboard,
    PanelLayer,
    PhysicalRect,
    PhysicalSize,
    Reserve,
    Shell,
    ShellCaps,
    ShellError,
    ShellEvent,
    WindowDesc,
    WindowId,
};

use super::harness::{
    Compositor,
    LAYOUT_SIZE,
    OUTPUT_NAME,
    OUTPUT_SIZE,
    OutputScale,
    SECOND_OUTPUT_NAME,
    SECOND_OUTPUT_SIZE,
    SECOND_OUTPUT_X,
    Session,
    TILED_APP_ID,
    WAIT,
    compositor,
    evdev,
    panel,
    tiled,
    wait_for_output,
    wm_focus,
    wm_focus_first_output,
    wm_output_enabled,
    wm_output_scale,
};

// ---------------------------------------------------------------------------
// Panels — wlr-layer-shell
// ---------------------------------------------------------------------------

/// Destroying a window takes it off the screen, which only the compositor
/// can say: a window freed on the client alone stays in sway's tree, still
/// holding its tile, until the connection closes.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn a_destroyed_window_gives_its_tile_back() {
    let mut session = Session::open();
    let first = session.create_mapped(&tiled("crcbl e2e tile one"));
    let second = session.create_mapped(&tiled("crcbl e2e tile two"));
    let half = PhysicalSize::new(OUTPUT_SIZE.width / 2, OUTPUT_SIZE.height);
    session.pump_until("two tiles side by side", |session| {
        session.size(first) == Some(half) && session.size(second) == Some(half)
    });

    session.shell.destroy_window(first).expect("destroy");
    session.pump_until("the survivor to take the whole output", |session| {
        session.size(second) == Some(OUTPUT_SIZE)
    });
    session.shell.destroy_window(second).expect("destroy");
}

/// The bar lyr is: a panel across the top that reserves its height, so tiled
/// windows stop below it, and gives the height back when it goes.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn a_reserving_panel_takes_its_edge_from_tiled_windows_and_gives_it_back() {
    const HEIGHT: u32 = 30;
    let mut session = Session::open();
    assert!(
        session
            .shell
            .caps()
            .contains(ShellCaps::PANEL | ShellCaps::PANEL_RESERVE),
        "sway implements wlr-layer-shell"
    );
    let window = session.create_mapped(&tiled("crcbl e2e beside the bar"));
    session.pump_until("the tiled window to fill the output", |session| {
        session.size(window) == Some(OUTPUT_SIZE)
    });

    let monitor = session.monitor_named(OUTPUT_NAME).id;
    let bar = session.create(&panel(
        "crcbl e2e bar",
        LogicalSize::new(0.0, f64::from(HEIGHT)),
        PanelDesc {
            namespace: "crcbl-e2e-bar",
            monitor: Some(monitor),
            anchor: PanelAnchor::TOP | PanelAnchor::LEFT | PanelAnchor::RIGHT,
            reserve: Reserve::OwnExtent,
            ..PanelDesc::default()
        },
    ));
    session.pump_until("the panel's first configure", |session| {
        session.size(bar).is_some()
    });
    assert_eq!(
        session.size(bar),
        Some(PhysicalSize::new(OUTPUT_SIZE.width, HEIGHT)),
        "stretched across the output by the compositor, at the height asked for"
    );
    let state = session.shell.window_state(bar).expect("live panel");
    assert_eq!(state.effective_mode(), Some(DisplayMode::Windowed));

    session.map(bar);
    let below = PhysicalSize::new(OUTPUT_SIZE.width, OUTPUT_SIZE.height - HEIGHT);
    session.pump_until("tiled windows to give up the bar's height", |session| {
        session.size(window) == Some(below)
    });

    session.shell.destroy_window(bar).expect("destroy");
    session.pump_until("the edge to come back", |session| {
        session.size(window) == Some(OUTPUT_SIZE)
    });
    session.shell.destroy_window(window).expect("destroy");
}

/// **S21: a bar on a fractionally scaled output is drawn at that scale.** A
/// panel is a layer surface, not an `xdg_toplevel`, and gets the same
/// fractional-scale and viewport objects; the compositor's logical width
/// (1920 / 1.5 = 1280) and the height asked for both come back at 1.5x.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn a_panel_on_a_fractional_output_is_configured_at_its_scale() {
    const HEIGHT: f64 = 30.0;
    let _restore = OutputScale;
    assert!(
        wm_output_scale(OUTPUT_NAME, "1.5"),
        "sway scales an output through IPC"
    );
    let mut session = Session::open();
    session.pump_until("the output's fractional scale", |session| {
        (session.monitor_named(OUTPUT_NAME).scale_factor - 1.5).abs() < 1e-9
    });
    let monitor = session.monitor_named(OUTPUT_NAME).id;
    let bar = session.create(&panel(
        "crcbl e2e scaled bar",
        LogicalSize::new(0.0, HEIGHT),
        PanelDesc {
            namespace: "crcbl-e2e-scaled-bar",
            monitor: Some(monitor),
            anchor: PanelAnchor::TOP | PanelAnchor::LEFT | PanelAnchor::RIGHT,
            ..PanelDesc::default()
        },
    ));
    session.pump_until("the bar's first configure", |session| {
        session.size(bar).is_some()
    });
    session.map(bar);
    session.pump_until("the bar's preferred scale", |session| {
        session
            .shell
            .window_state(bar)
            .expect("live bar")
            .scale_factor()
            .is_some_and(|scale| (scale - 1.0).abs() > 1e-9)
    });
    let state = session.shell.window_state(bar).expect("live bar");
    let scale = state.scale_factor().expect("configured");
    assert!(
        (scale - 1.5).abs() < 1e-9,
        "fractional-scale-v1 reaches a layer surface too, not the integer 2; got {scale}"
    );
    assert_eq!(
        state.size(),
        Some(PhysicalSize::new(OUTPUT_SIZE.width, 45)),
        "the output's 1280 logical pixels and the 30 asked for, both at 1.5"
    );
    session.shell.destroy_window(bar).expect("destroy");
}

/// lyr's bar on reload: the same panel made taller in place, configured at
/// its new height, with the tiled window giving up the new height too; a
/// change of namespace, and a window that is not a panel, are refused.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn a_reconfigured_panel_is_configured_at_its_new_height_and_reserves_it() {
    const HEIGHT: u32 = 30;
    const TALLER: u32 = 50;
    let mut session = Session::open();
    let window = session.create_mapped(&tiled("crcbl e2e beside the growing bar"));
    session.pump_until("the tiled window to fill the output", |session| {
        session.size(window) == Some(OUTPUT_SIZE)
    });

    let monitor = session.monitor_named(OUTPUT_NAME).id;
    let desc = PanelDesc {
        namespace: "crcbl-e2e-growing-bar",
        monitor: Some(monitor),
        anchor: PanelAnchor::TOP | PanelAnchor::LEFT | PanelAnchor::RIGHT,
        reserve: Reserve::OwnExtent,
        ..PanelDesc::default()
    };
    let bar = session.create(&panel(
        "crcbl e2e growing bar",
        LogicalSize::new(0.0, f64::from(HEIGHT)),
        desc,
    ));
    session.pump_until("the panel's first configure", |session| {
        session.size(bar) == Some(PhysicalSize::new(OUTPUT_SIZE.width, HEIGHT))
    });
    session.map(bar);
    session.pump_until("tiled windows to give up the bar's height", |session| {
        session.size(window)
            == Some(PhysicalSize::new(
                OUTPUT_SIZE.width,
                OUTPUT_SIZE.height - HEIGHT,
            ))
    });

    session
        .shell
        .set_panel(bar, LogicalSize::new(0.0, f64::from(TALLER)), &desc)
        .expect("set_panel");
    // sway configures a layer surface from the handler of the commit that
    // changed it, so one roundtrip has the configure queued and one pump
    // applies it. Polling instead passed with `set_panel`'s own commit
    // removed: a later configure's acknowledging commit carried the pending
    // layer state. The roundtrip only queues what it reads, so nothing this
    // client sends between `set_panel` and the pump can stand in for it.
    crcbl_shell::wayland_test_support::roundtrip(&*session.shell, bar).expect("roundtrip");
    session.pump();
    assert_eq!(
        session.size(bar),
        Some(PhysicalSize::new(OUTPUT_SIZE.width, TALLER)),
        "the configure that answers set_panel's commit"
    );
    session.pump_until("tiled windows to give up the new height", |session| {
        session.size(window)
            == Some(PhysicalSize::new(
                OUTPUT_SIZE.width,
                OUTPUT_SIZE.height - TALLER,
            ))
    });

    let renamed = PanelDesc {
        namespace: "crcbl-e2e-renamed-bar",
        ..desc
    };
    assert!(
        matches!(
            session
                .shell
                .set_panel(bar, LogicalSize::new(0.0, 1.0), &renamed),
            Err(ShellError::InvalidDescriptor(_))
        ),
        "a layer surface's namespace is fixed"
    );
    assert!(
        matches!(
            session
                .shell
                .set_panel(window, LogicalSize::new(0.0, 1.0), &desc),
            Err(ShellError::InvalidDescriptor(_))
        ),
        "a toplevel is not a panel"
    );
    session.shell.destroy_window(bar).expect("destroy");
    session.shell.destroy_window(window).expect("destroy");
}

/// The size the panel-size tests' menu starts at.
const MENU_BIG: PhysicalSize = PhysicalSize::new(200, 150);

/// What they shrink it to.
const MENU_SMALL: PhysicalSize = PhysicalSize::new(100, 50);

/// `size` at scale 1, as `set_panel` takes it.
fn logical_of(size: PhysicalSize) -> LogicalSize {
    LogicalSize::new(f64::from(size.width), f64::from(size.height))
}

/// An overlay menu of its own size on the first output, configured at
/// [`MENU_BIG`] and given a buffer by `present`, so it is on screen.
///
/// Not [`Session::map`]: that draws a window again at every `Resized`, and
/// these tests choose which frame comes when.
fn shrinking_menu(
    session: &mut Session,
    namespace: &'static str,
    present: fn(&dyn Shell, WindowId, PhysicalSize) -> Result<(), ShellError>,
) -> (WindowId, PanelDesc<'static>) {
    let desc = PanelDesc {
        namespace,
        monitor: Some(session.monitor_named(OUTPUT_NAME).id),
        anchor: PanelAnchor::TOP | PanelAnchor::LEFT,
        layer: PanelLayer::Overlay,
        ..PanelDesc::default()
    };
    let menu = session.create(&panel(namespace, logical_of(MENU_BIG), desc));
    session.pump_until("the panel's first configure", |session| {
        session.size(menu) == Some(MENU_BIG)
    });
    present(&*session.shell, menu, MENU_BIG).expect("the first frame");
    // The `wl_surface.enter` that puts it on screen, read before set_panel.
    answered(session, menu);
    (menu, desc)
}

/// Everything the compositor has answered so far, applied: as in the growing
/// bar's test, a configure answering a commit is queued by one roundtrip and
/// applied by one pump, so none after this means nothing committed for one.
fn answered(session: &mut Session, window: WindowId) {
    crcbl_shell::wayland_test_support::roundtrip(&*session.shell, window).expect("roundtrip");
    session.pump();
}

/// The size the compositor last configured `window` at: what it has applied,
/// where [`Session::size`] is what the window was told.
fn compositor_size(session: &Session, window: WindowId) -> Option<PhysicalSize> {
    crcbl_shell::wayland_test_support::last_configure(&*session.shell, window).expect("live")
}

/// Whether the window was told `size` by a `Resized` since the events were
/// last taken.
fn told(session: &Session, window: WindowId, size: PhysicalSize) -> bool {
    session.events.iter().any(|event| {
        matches!(event, ShellEvent::Resized { window: resized, size: new, .. }
            if *resized == window && *new == size)
    })
}

/// lyr's menu shrinking: a panel on screen given a new size of its own is
/// told it at once, and takes it with the frame drawn at that size, not
/// before, so the compositor never has the old frame to stretch over the new
/// rectangle.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn a_panel_on_screen_takes_its_new_size_with_its_next_frame() {
    let mut session = Session::open();
    let (menu, desc) = shrinking_menu(
        &mut session,
        "crcbl-e2e-shrinking-menu",
        crcbl_shell::wayland_test_support::present_at,
    );
    session.events.clear();

    session
        .shell
        .set_panel(menu, logical_of(MENU_SMALL), &desc)
        .expect("set_panel");
    answered(&mut session, menu);
    assert!(
        told(&session, menu, MENU_SMALL),
        "the size is the panel's own, so it is told at once: {:?}",
        session.names()
    );
    assert_eq!(session.size(menu), Some(MENU_SMALL));
    assert_eq!(
        compositor_size(&session, menu),
        Some(MENU_BIG),
        "the new size waits for a frame drawn at it"
    );

    crcbl_shell::wayland_test_support::present_at(&*session.shell, menu, MENU_SMALL)
        .expect("present");
    session.pump_until("the compositor to configure the frame's size", |session| {
        compositor_size(session, menu) == Some(MENU_SMALL)
    });
    session.shell.destroy_window(menu).expect("destroy");
}

/// **A frame drawn before the caller heard of the new size carries none of
/// it.** The loop's frame in flight when `set_panel` is made is at the old
/// size; presented, it keeps the old geometry, and the frame at the new size
/// still lands it after.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn a_frame_at_the_old_size_carries_nothing_of_a_new_one() {
    let mut session = Session::open();
    let (menu, desc) = shrinking_menu(
        &mut session,
        "crcbl-e2e-old-frame-menu",
        crcbl_shell::wayland_test_support::present_at,
    );
    session
        .shell
        .set_panel(menu, logical_of(MENU_SMALL), &desc)
        .expect("set_panel");
    crcbl_shell::wayland_test_support::present_at(&*session.shell, menu, MENU_BIG)
        .expect("a frame at the old size");
    answered(&mut session, menu);
    assert_eq!(
        compositor_size(&session, menu),
        Some(MENU_BIG),
        "the old frame's commit did not carry the new size"
    );

    crcbl_shell::wayland_test_support::present_at(&*session.shell, menu, MENU_SMALL)
        .expect("a frame at the new size");
    session.pump_until("the compositor to configure the frame's size", |session| {
        compositor_size(session, menu) == Some(MENU_SMALL)
    });
    session.shell.destroy_window(menu).expect("destroy");
}

/// A later `set_panel` replaces the request waiting for its frame: asking
/// for that size again, or changing only a margin while it waits, waits too,
/// and a stretched request replaces it and is committed at once, with its
/// configure.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn a_later_set_panel_replaces_the_one_waiting() {
    let mut session = Session::open();
    let (menu, desc) = shrinking_menu(
        &mut session,
        "crcbl-e2e-twice-shrunk-menu",
        crcbl_shell::wayland_test_support::present_at,
    );
    let moved = PanelDesc {
        margins: Margins {
            top: 10.0,
            left: 10.0,
            ..Margins::default()
        },
        ..desc
    };
    for (what, again) in [("the same size again", desc), ("a new margin", moved)] {
        session
            .shell
            .set_panel(menu, logical_of(MENU_SMALL), &desc)
            .expect("set_panel");
        session
            .shell
            .set_panel(menu, logical_of(MENU_SMALL), &again)
            .expect("set_panel again");
        answered(&mut session, menu);
        assert_eq!(
            compositor_size(&session, menu),
            Some(MENU_BIG),
            "{what} leaves the new size waiting for a frame drawn at it"
        );

        crcbl_shell::wayland_test_support::present_at(&*session.shell, menu, MENU_SMALL)
            .expect("present");
        session.pump_until("the size the frame was drawn at", |session| {
            compositor_size(session, menu) == Some(MENU_SMALL)
        });
        // Back to the big size for the next case, the frame with it.
        session
            .shell
            .set_panel(menu, logical_of(MENU_BIG), &desc)
            .expect("set_panel back");
        crcbl_shell::wayland_test_support::present_at(&*session.shell, menu, MENU_BIG)
            .expect("present");
        session.pump_until("the big size again", |session| {
            compositor_size(session, menu) == Some(MENU_BIG)
        });
    }

    session
        .shell
        .set_panel(menu, logical_of(MENU_SMALL), &desc)
        .expect("set_panel");
    let across_the_top = PanelDesc {
        anchor: PanelAnchor::TOP | PanelAnchor::LEFT | PanelAnchor::RIGHT,
        ..desc
    };
    session
        .shell
        .set_panel(
            menu,
            LogicalSize::new(0.0, f64::from(MENU_SMALL.height)),
            &across_the_top,
        )
        .expect("set_panel stretched");
    answered(&mut session, menu);
    let stretched = PhysicalSize::new(OUTPUT_SIZE.width, MENU_SMALL.height);
    assert_eq!(
        compositor_size(&session, menu),
        Some(stretched),
        "a stretched request is committed at once, the waiting size with it gone"
    );
    assert_eq!(
        session.size(menu),
        Some(stretched),
        "and told by its configure"
    );
    session.shell.destroy_window(menu).expect("destroy");
}

/// Moves `input`'s pointer to `(x, y)` on the first output until `seen`
/// holds, or fails naming `what`.
///
/// The pointer is moved again each round, a pixel apart, rather than once:
/// the seat gains its pointer asynchronously after `VirtualInput::attach`, so
/// a first motion can come before the backend has a `wl_pointer` to hear it,
/// and Hyprland sends no `enter` for a motion to where the cursor already is.
fn point_until(
    session: &mut Session,
    input: &VirtualInput,
    (x, y): (u32, u32),
    what: &str,
    seen: impl Fn(&Session) -> bool,
) {
    let deadline = Instant::now() + WAIT;
    for round in 0u32.. {
        input.move_to(x + round % 2, y, LAYOUT_SIZE);
        session.pump();
        if seen(session) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "timed out after {WAIT:?} waiting for {what}; events so far: {:?}",
            session.names()
        );
        session.shell.wait_events(Some(Duration::from_millis(20)));
    }
}

/// Whether the pointer entered `window` near surface-local `x`.
fn entered_at(session: &Session, window: WindowId, x: u32) -> bool {
    session.events.iter().any(|event| match event {
        ShellEvent::PointerFocus {
            window: w,
            entered: true,
            position,
            ..
        }
        | ShellEvent::PointerMotion {
            window: w,
            abs: position,
            ..
        } => *w == window && position.is_some_and(|at| (at.x - f64::from(x)).abs() < 2.0),
        _ => false,
    })
}

/// **An input region set while a new size waits goes with its frame**, as
/// the pointer shows: before the frame, a point on the old menu outside the
/// new region is still the menu's; after it, a point inside the small menu but
/// outside the region is not. Committing the region at once would make the
/// first point not the menu's, and used to commit the waiting size with it,
/// onto the old buffer.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn an_input_region_set_while_a_size_waits_rides_with_its_frame() {
    let mut session = Session::open();
    let (menu, desc) = shrinking_menu(
        &mut session,
        "crcbl-e2e-region-menu",
        crcbl_shell::wayland_test_support::present_at,
    );
    let input = VirtualInput::attach(&*session.shell, menu).expect("virtual devices");
    session
        .shell
        .set_panel(menu, logical_of(MENU_SMALL), &desc)
        .expect("set_panel");
    // The left half of the small menu.
    let half = MENU_SMALL.width / 2;
    let region = [PhysicalRect::new(0, 0, half, MENU_SMALL.height)];
    session
        .shell
        .set_input_region(menu, Some(&region))
        .expect("set_input_region");
    answered(&mut session, menu);
    session.take_names();

    // On the big menu still up, outside the region waiting for its frame.
    let beyond = (MENU_BIG.width - 20, MENU_BIG.height - 20);
    point_until(
        &mut session,
        &input,
        beyond,
        "the pointer on the old menu, its whole surface still taking it",
        |session| entered_at(session, menu, beyond.0),
    );
    assert_eq!(
        compositor_size(&session, menu),
        Some(MENU_BIG),
        "the region's commit did not carry the new size"
    );

    crcbl_shell::wayland_test_support::present_at(&*session.shell, menu, MENU_SMALL)
        .expect("present");
    session.pump_until("the size the frame was drawn at", |session| {
        compositor_size(session, menu) == Some(MENU_SMALL)
    });

    session.take_names();
    let inside = (half / 2, MENU_SMALL.height / 2);
    point_until(
        &mut session,
        &input,
        inside,
        "the pointer in the region",
        |session| entered_at(session, menu, inside.0),
    );
    session.take_names();
    point_until(
        &mut session,
        &input,
        (half + half / 2, MENU_SMALL.height / 2),
        "the pointer to leave the small menu outside its region",
        |session| {
            session.events.iter().any(|event| {
                matches!(event, ShellEvent::PointerFocus { window, entered: false, .. }
                    if *window == menu)
            })
        },
    );
    drop(input);
    session.shell.destroy_window(menu).expect("destroy");
}

/// **A panel whose frames never come through its hook takes a new size at
/// once**, as it did before frames carried their geometry: nothing would
/// ever send a size left waiting for one, and the configure is what tells it.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn a_panel_presented_without_its_hook_takes_a_new_size_at_once() {
    let mut session = Session::open();
    let (menu, desc) = shrinking_menu(
        &mut session,
        "crcbl-e2e-raw-menu",
        crcbl_shell::wayland_test_support::present_raw,
    );
    session
        .shell
        .set_panel(menu, logical_of(MENU_SMALL), &desc)
        .expect("set_panel");
    answered(&mut session, menu);
    assert_eq!(
        compositor_size(&session, menu),
        Some(MENU_SMALL),
        "committed at once, with no frame"
    );
    assert_eq!(
        session.size(menu),
        Some(MENU_SMALL),
        "told by the configure"
    );
    session.shell.destroy_window(menu).expect("destroy");
}

/// The launcher pikr is: an unanchored overlay that takes the keyboard when it
/// maps, so the keys typed the moment it appears are its own.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn an_exclusive_panel_takes_the_keyboard_when_it_maps() {
    let mut session = Session::open();
    let size = LogicalSize::new(400.0, 300.0);
    assert!(
        session.shell.caps().contains(ShellCaps::TRANSPARENT),
        "a Wayland compositor blends a surface by its alpha"
    );
    let launcher = session.create(&WindowDesc {
        transparent: true,
        ..panel(
            "crcbl e2e launcher",
            size,
            PanelDesc {
                layer: PanelLayer::Overlay,
                keyboard: PanelKeyboard::Exclusive,
                ..PanelDesc::default()
            },
        )
    });
    assert!(
        session
            .shell
            .surface_target(launcher)
            .expect("live panel")
            .transparent(),
        "the surface target says the panel is transparent, so GpuContext asks for \
         premultiplied alpha"
    );
    session.pump_until("the panel's first configure", |session| {
        session.size(launcher).is_some()
    });
    let scale = session
        .shell
        .window_state(launcher)
        .expect("live panel")
        .scale_factor()
        .expect("configured");
    assert_eq!(
        session.size(launcher),
        Some(size.to_physical(scale)),
        "an unanchored panel is the size it asked for"
    );

    session.map(launcher);
    let input = VirtualInput::attach(&*session.shell, launcher).expect("virtual devices");
    session.pump_until("the panel to take the keyboard", |session| {
        session
            .shell
            .window_state(launcher)
            .is_ok_and(|state| state.focused)
    });

    session.take_names();
    input.tap(evdev::KEY_A);
    session.pump_until("the key, delivered to the panel", |session| {
        session.events.iter().any(|event| {
            matches!(
                event,
                ShellEvent::Key {
                    window,
                    state: ButtonState::Pressed,
                    ..
                } if *window == launcher
            )
        })
    });

    // A held key repeats on a panel exactly as on a toplevel.
    input.key(evdev::KEY_A, true);
    session.pump_until("a repeat on the panel", |session| {
        session.events.iter().any(|event| {
            matches!(
                event,
                ShellEvent::Key {
                    window,
                    repeat: true,
                    ..
                } if *window == launcher
            )
        })
    });
    input.key(evdev::KEY_A, false);

    drop(input);
    session.shell.destroy_window(launcher).expect("destroy");
}

/// An on-demand panel takes the keyboard when clicked, like a window, and
/// gives it up when the user focuses one: pikr's focus gained and lost.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn an_on_demand_panel_takes_the_keyboard_on_a_click_and_gives_it_back() {
    let mut session = Session::open();
    let window = session.create_mapped(&tiled("crcbl e2e under the panel"));
    let panel_window = session.create(&panel(
        "crcbl e2e on-demand panel",
        LogicalSize::new(400.0, 300.0),
        PanelDesc {
            keyboard: PanelKeyboard::OnDemand,
            ..PanelDesc::default()
        },
    ));
    session.pump_until("the panel's first configure", |session| {
        session.size(panel_window).is_some()
    });
    session.map(panel_window);
    let input = VirtualInput::attach(&*session.shell, panel_window).expect("virtual devices");
    let focused = |session: &Session, which: WindowId| {
        session
            .shell
            .window_state(which)
            .is_ok_and(|state| state.focused)
    };
    // Where the compositors part: sway leaves the keyboard with the tiled
    // window until the panel is clicked, and Hyprland gives an OnDemand panel
    // the keyboard as it maps (seen on 0.56.2). From the same state on both —
    // the tiled window focused — the click and the hand-back are tested alike.
    if compositor() == Compositor::Hyprland {
        session.pump_until(
            "Hyprland to give the mapped panel the keyboard",
            |session| focused(session, panel_window) && !focused(session, window),
        );
        assert!(
            wm_focus(TILED_APP_ID),
            "Hyprland focuses a window through IPC"
        );
    }
    session.pump_until("the tiled window to have the keyboard", |session| {
        focused(session, window)
    });

    // The panel is centred on the first output, so its middle is the output's.
    input.move_to(OUTPUT_SIZE.width / 2, OUTPUT_SIZE.height / 2, LAYOUT_SIZE);
    input.button(evdev::BTN_LEFT, true);
    input.button(evdev::BTN_LEFT, false);
    session.pump_until("the clicked panel to take the keyboard", |session| {
        focused(session, panel_window) && !focused(session, window)
    });

    assert!(wm_focus(TILED_APP_ID), "sway focuses a window through IPC");
    session.pump_until("the panel to give the keyboard back", |session| {
        !focused(session, panel_window) && focused(session, window)
    });

    drop(input);
    session.shell.destroy_window(panel_window).expect("destroy");
    session.shell.destroy_window(window).expect("destroy");
}

/// Turns the second output back on when dropped, so a failure part-way through the
/// unplug test does not leave every later test with one output.
struct OutputEnabled;

impl Drop for OutputEnabled {
    fn drop(&mut self) {
        wm_output_enabled(SECOND_OUTPUT_NAME, true);
        wait_for_output(SECOND_OUTPUT_NAME, |monitor| {
            monitor.bounds.x == SECOND_OUTPUT_X
                && monitor.bounds.y == 0
                && monitor.size() == SECOND_OUTPUT_SIZE
        });
        // An output coming back can take the focus with it, and the suite
        // opens every window on the focused workspace; see the sway config.
        wm_focus_first_output();
    }
}

/// A bar on a monitor that goes away is asked to close, and the monitor's
/// removal is an event naming it before the list that no longer has it.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn unplugging_a_monitor_names_it_and_asks_its_panels_to_close() {
    let mut session = Session::open();
    let monitor = session.monitor_named(SECOND_OUTPUT_NAME).id;
    let bar = session.create(&panel(
        "crcbl e2e bar on the second output",
        LogicalSize::new(0.0, 30.0),
        PanelDesc {
            monitor: Some(monitor),
            anchor: PanelAnchor::TOP | PanelAnchor::LEFT | PanelAnchor::RIGHT,
            ..PanelDesc::default()
        },
    ));
    session.pump_until("the panel's first configure", |session| {
        session.size(bar).is_some()
    });
    assert_eq!(
        session.size(bar).map(|size| size.width),
        Some(SECOND_OUTPUT_SIZE.width),
        "the panel is on the output it asked for"
    );
    session.map(bar);
    session.settle(Duration::from_millis(200));
    session.take_names();

    let _restore = OutputEnabled;
    assert!(
        wm_output_enabled(SECOND_OUTPUT_NAME, false),
        "sway disables an output through IPC, which withdraws its wl_output"
    );
    session.pump_until("the monitor list without the second output", |session| {
        session.names().contains(&"MonitorsChanged") && session.shell.monitor(monitor).is_none()
    });
    let removed = session
        .events
        .iter()
        .position(|event| *event == ShellEvent::MonitorRemoved { monitor })
        .expect("a MonitorRemoved named the output");
    let changed = session
        .events
        .iter()
        .rposition(|event| *event == ShellEvent::MonitorsChanged)
        .expect("a MonitorsChanged");
    assert!(removed < changed, "the removal comes before the new list");
    let closes = session
        .events
        .iter()
        .take(changed)
        .filter(|event| **event == ShellEvent::CloseRequested { window: bar })
        .count();
    assert_eq!(
        closes,
        1,
        "one close request by the new list, though the compositor and the \
         monitor list both say so: {:?}",
        session.names()
    );

    session
        .shell
        .reply_close_request(bar, CloseReply::Close)
        .expect("close");
}

/// A click on a panel — a notification's toast — gives an activation token,
/// which a daemon hands the program whose window the click should raise. The
/// compositor makes a fresh one for every request.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn a_click_on_a_panel_gives_an_activation_token() {
    let mut session = Session::open();
    let toast = session.create(&panel(
        "crcbl e2e toast",
        LogicalSize::new(0.0, 30.0),
        PanelDesc {
            anchor: PanelAnchor::TOP | PanelAnchor::LEFT | PanelAnchor::RIGHT,
            layer: PanelLayer::Top,
            ..PanelDesc::default()
        },
    ));
    session.pump_until("the toast's first configure", |session| {
        session.size(toast).is_some()
    });
    session.map(toast);
    let input = VirtualInput::attach(&*session.shell, toast).expect("virtual devices");
    input.move_to(OUTPUT_SIZE.width / 2, 15, LAYOUT_SIZE);
    // sway drops a button pressed before the pointer has entered the surface.
    session.pump_until("the pointer on the toast", |session| {
        session.events.iter().any(|event| {
            matches!(
                event,
                ShellEvent::PointerFocus { window, entered: true, .. } if *window == toast
            )
        })
    });
    input.button(evdev::BTN_LEFT, true);
    input.button(evdev::BTN_LEFT, false);
    session.pump_until("the click on the toast", |session| {
        session.events.iter().any(|event| {
            matches!(
                event,
                ShellEvent::Button {
                    window,
                    state: ButtonState::Released,
                    ..
                } if *window == toast
            )
        })
    });

    let first = session
        .shell
        .activation_token(toast)
        .expect("a token")
        .expect("the compositor has xdg-activation-v1");
    let second = session
        .shell
        .activation_token(toast)
        .expect("a token")
        .expect("the compositor has xdg-activation-v1");
    assert!(!first.is_empty());
    assert_ne!(first, second, "each request gets its own token");

    session.shell.destroy_window(toast).expect("destroy");
    assert!(matches!(
        session.shell.activation_token(toast),
        Err(ShellError::InvalidWindow { .. })
    ));
}
