//! The Wayland backend against a real compositor.
//!
//! Run with `crates/crcbl-shell/tests/run-wayland-e2e.sh`, which starts a
//! private headless sway and turns these on. They are gated twice — behind the
//! `wayland-e2e` feature *and* `#[ignore]` — so that
//! `cargo nextest run --workspace --all-features` stays green on a machine with
//! no compositor, which is every CI runner except the one job that launches one.
//! The harness fails when the suite reports zero tests run, which is the
//! counter-measure to `docs/process.md`'s "silently skipped e2e" trap.
//!
//! # What these are for
//!
//! `HeadlessShell` is a *model* of a compositor. These tests are the only thing
//! that can tell us where the model is wrong, so they assert against the P0.4
//! contract rather than against the backend's own idea of itself, and they go
//! through [`crcbl_shell::open_backend`] and `dyn Shell` — no backend type is
//! named anywhere in this suite, exactly as a consumer would have it.

#![cfg(all(desktop_unix, feature = "wayland-e2e"))]

use std::time::{
    Duration,
    Instant,
};

use crcbl_shell::wayland_test_support::VirtualInput;
use crcbl_shell::{
    ButtonState,
    CloseReply,
    DisplayMode,
    KeyCode,
    LogicalPoint,
    LogicalRect,
    LogicalSize,
    Margins,
    PanelAnchor,
    PanelDesc,
    PanelKeyboard,
    PanelLayer,
    PhysicalRect,
    PhysicalSize,
    PopupDesc,
    PopupInput,
    PopupPlacement,
    Reserve,
    Shell,
    ShellCaps,
    ShellError,
    ShellEvent,
    WindowDesc,
    WindowId,
    WindowRole,
};

use harness::{
    APP_ID,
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
    desc,
    evdev,
    panel,
    tiled,
    wait_for_output,
    wm_focus,
    wm_focus_first_output,
    wm_output_enabled,
    wm_output_scale,
};

#[path = "wayland_e2e/clipboard.rs"]
mod clipboard;
#[path = "wayland_e2e/harness.rs"]
mod harness;
#[path = "wayland_e2e/input.rs"]
mod input;
#[path = "wayland_e2e/window.rs"]
mod window;

/// **An event someone else read off the socket is not left waiting behind a
/// sleep.** Mesa's Vulkan WSI reads the shared display during a present, which
/// moves the shell's own pending events into libwayland's queue without
/// dispatching them; the next `wait_events` then has events in hand and a quiet
/// socket. It slept the whole timeout there, so a press reached `pump` only
/// with the next socket activity, up to a second late (lyr, on Hyprland).
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn an_event_already_read_off_the_socket_ends_the_wait() {
    /// Far longer than any wait that found its events at once can take.
    const LONG_WAIT: Duration = Duration::from_secs(3);
    /// What "at once" may cost, scheduler noise included.
    const PROMPT: Duration = Duration::from_millis(500);

    let mut session = Session::open();
    let (window, input) = session.with_input("crcbl e2e read elsewhere");
    input.move_to(960, 540, LAYOUT_SIZE);
    session.pump_until("the pointer to enter", |session| {
        session.names().contains(&"PointerFocus")
    });
    session.take_names();

    input.button(evdev::BTN_LEFT, true);
    // Read what arrives into the queue the way the WSI would, dispatching
    // nothing, then wait: every wait here follows a read that found events, so
    // each has events in hand and must end at once. A motion still in flight
    // can arrive before the press, hence the loop until the press is out.
    let deadline = Instant::now() + WAIT;
    while !session.names().contains(&"Button") {
        assert!(
            Instant::now() < deadline,
            "the press never reached the shell"
        );
        if !crcbl_shell::wayland_test_support::read_without_dispatching(&*session.shell, window, 50)
            .expect("read")
        {
            continue;
        }
        let started = Instant::now();
        session.shell.wait_events(Some(LONG_WAIT));
        let waited = started.elapsed();
        assert!(
            waited < PROMPT,
            "wait_events held events it already had for {waited:?} of its {LONG_WAIT:?}"
        );
        session.pump();
    }

    input.button(evdev::BTN_LEFT, false);
    drop(input);
    session.shell.destroy_window(window).expect("destroy");
}

/// How long the waking thread lets the wait settle before it rings.
const RING_AFTER: Duration = Duration::from_millis(50);

/// How long a wait sleeps to show the queue is quiet: one that sleeps it out
/// found nothing pending, so a quicker return after it is the ring's.
const QUIET: Duration = Duration::from_millis(100);

/// Pumps until a short wait sleeps out its timeout, so nothing queued ends the
/// next wait for reasons of its own.
fn settle(session: &mut Session) {
    let deadline = Instant::now() + WAIT;
    while Instant::now() < deadline {
        session.pump();
        let start = Instant::now();
        session.shell.wait_events(Some(QUIET));
        if start.elapsed() >= QUIET {
            return;
        }
    }
    panic!(
        "the queue never went quiet in {WAIT:?}; events: {:?}",
        session.names()
    );
}

#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn a_waker_ends_a_wait_from_another_thread_and_rings_coalesce() {
    let mut session = Session::open();
    let waker = session.shell.waker().expect("Wayland has a waker");

    settle(&mut session);
    let ringer = waker.clone();
    let thread = std::thread::spawn(move || {
        std::thread::sleep(RING_AFTER);
        ringer.wake();
    });
    let start = Instant::now();
    session.shell.wait_events(Some(WAIT));
    let slept = start.elapsed();
    thread.join().expect("the ringing thread");
    assert!(
        slept < WAIT / 2,
        "a ring from another thread did not end the wait: it slept {slept:?}"
    );

    // A ring with no wait running ends the next one, and many are one: the
    // wait after that sleeps out its timeout.
    settle(&mut session);
    for _ in 0..3 {
        waker.wake();
    }
    session.pump();
    let start = Instant::now();
    session.shell.wait_events(Some(WAIT));
    assert!(
        start.elapsed() < WAIT / 2,
        "a ring rung before the wait did not end it: it slept {:?}",
        start.elapsed()
    );
    let start = Instant::now();
    session.shell.wait_events(Some(QUIET));
    assert!(
        start.elapsed() >= QUIET / 2,
        "three rings ended more than one wait: the next returned after {:?}",
        start.elapsed()
    );
}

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

// ---------------------------------------------------------------------------
// Popups — xdg_popup
// ---------------------------------------------------------------------------

/// A popup descriptor against `parent`, with everything else at its default.
fn popup<'a>(title: &'a str, size: LogicalSize, popup: PopupDesc) -> WindowDesc<'a> {
    WindowDesc {
        title,
        app_id: APP_ID,
        size,
        role: WindowRole::Popup(popup),
        ..WindowDesc::default()
    }
}

/// A menu below a button: the compositor configures it at the size it asked
/// for, and it goes when its window goes, before the window.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn a_menu_opens_at_its_size_and_goes_with_its_window() {
    let mut session = Session::open();
    assert!(session.shell.caps().contains(ShellCaps::POPUP));
    let window = session.create_mapped(&desc(
        "crcbl e2e menu owner",
        LogicalSize::new(500.0, 400.0),
    ));
    let size = LogicalSize::new(200.0, 150.0);
    let menu = session.create(&popup(
        "crcbl e2e menu",
        size,
        PopupDesc {
            parent: window,
            anchor: LogicalRect::new(LogicalPoint::new(10.0, 10.0), LogicalSize::new(100.0, 20.0)),
            placement: PopupPlacement::Below,
            input: PopupInput::Pointer,
        },
    ));
    session.pump_until("the menu's first configure", |session| {
        session.size(menu).is_some()
    });
    let scale = session
        .shell
        .window_state(menu)
        .expect("live menu")
        .scale_factor()
        .expect("configured");
    assert_eq!(session.size(menu), Some(size.to_physical(scale)));

    session.take_names();
    session.shell.destroy_window(window).expect("destroy");
    session.pump();
    let destroyed: Vec<WindowId> = session
        .events
        .iter()
        .filter_map(|event| match event {
            ShellEvent::WindowDestroyed { window } => Some(*window),
            _ => None,
        })
        .collect();
    assert_eq!(
        destroyed,
        [menu, window],
        "the popup first, then its window"
    );
    assert!(session.shell.window_state(menu).is_err());
}

/// A menu moved to a new anchor at a new size: the compositor answers with a
/// configure at the size asked for. Where it went is the compositor's to
/// know, not a client's.
///
/// **Only where the compositor's `xdg_wm_base` reaches 3.** CI's sway, on
/// wlroots 0.17, offers less, so there this test holds the other half: the
/// capability is clear and the request is refused as `Unsupported` rather
/// than sent to a compositor that would kill the connection over it.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn a_repositioned_menu_is_configured_at_its_new_size_or_refused_without_v3() {
    let mut session = Session::open();
    let window = session.create_mapped(&desc(
        "crcbl e2e repositioned menu owner",
        LogicalSize::new(500.0, 400.0),
    ));
    let menu = session.create(&popup(
        "crcbl e2e repositioned menu",
        LogicalSize::new(200.0, 150.0),
        PopupDesc {
            parent: window,
            anchor: LogicalRect::new(LogicalPoint::new(10.0, 10.0), LogicalSize::new(100.0, 20.0)),
            placement: PopupPlacement::Below,
            input: PopupInput::Pointer,
        },
    ));
    session.pump_until("the menu's first configure", |session| {
        session.size(menu).is_some()
    });
    let scale = session
        .shell
        .window_state(menu)
        .expect("live menu")
        .scale_factor()
        .expect("configured");

    let moved = LogicalSize::new(240.0, 90.0);
    let result = session.shell.reposition_popup(
        menu,
        LogicalRect::new(LogicalPoint::new(60.0, 10.0), LogicalSize::new(100.0, 20.0)),
        moved,
    );
    if !session.shell.caps().contains(ShellCaps::POPUP_REPOSITION) {
        assert!(
            matches!(result, Err(ShellError::Unsupported { .. })),
            "without xdg_wm_base 3 the request is refused: {result:?}"
        );
        println!("crcbl wayland e2e: this compositor cannot reposition a popup; refused");
        session.shell.destroy_window(window).expect("destroy");
        return;
    }
    result.expect("reposition");
    session.pump_until("the menu's configure at its new size", |session| {
        session.size(menu) == Some(moved.to_physical(scale))
    });
    assert!(
        matches!(
            session.shell.reposition_popup(
                window,
                LogicalRect::new(LogicalPoint::new(0.0, 0.0), LogicalSize::new(1.0, 1.0)),
                moved,
            ),
            Err(ShellError::InvalidDescriptor(_))
        ),
        "a toplevel is not a popup"
    );
    session.shell.destroy_window(window).expect("destroy");
}

/// The calendar a bar opens: a popup whose parent is a layer surface, which
/// layer-shell adopts with `get_popup`.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn a_panel_opens_a_popup() {
    let mut session = Session::open();
    let bar = session.create(&panel(
        "crcbl e2e bar with a popup",
        LogicalSize::new(0.0, 30.0),
        PanelDesc {
            anchor: PanelAnchor::TOP | PanelAnchor::LEFT | PanelAnchor::RIGHT,
            ..PanelDesc::default()
        },
    ));
    session.pump_until("the bar's first configure", |session| {
        session.size(bar).is_some()
    });
    session.map(bar);
    let calendar = session.create(&popup(
        "crcbl e2e calendar",
        LogicalSize::new(300.0, 250.0),
        PopupDesc {
            parent: bar,
            anchor: LogicalRect::new(LogicalPoint::new(800.0, 0.0), LogicalSize::new(120.0, 30.0)),
            placement: PopupPlacement::Below,
            input: PopupInput::Passthrough,
        },
    ));
    session.pump_until("the calendar's first configure", |session| {
        session.size(calendar).is_some()
    });
    session.shell.destroy_window(bar).expect("destroy");
    assert!(session.shell.window_state(calendar).is_err());
}

/// Focuses workspace 1, the first output's, when dropped.
struct FirstOutputFocused;

impl Drop for FirstOutputFocused {
    fn drop(&mut self) {
        wm_focus_first_output();
    }
}

/// A grabbing popup — a menu — is dismissed by a click outside it, and the
/// dismissal is a close request the program answers.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn a_grabbing_popup_is_dismissed_by_a_click_outside_it() {
    let mut session = Session::open();
    let (window, input) = session.with_input("crcbl e2e grab owner");
    // A click inside the window: the input serial the grab quotes.
    input.move_to(100, 100, LAYOUT_SIZE);
    input.button(evdev::BTN_LEFT, true);
    input.button(evdev::BTN_LEFT, false);
    session.pump_until("the click", |session| {
        session
            .events
            .iter()
            .filter(|event| event.name() == "Button")
            .count()
            >= 2
    });

    let menu = session.create(&popup(
        "crcbl e2e grabbing menu",
        LogicalSize::new(200.0, 100.0),
        PopupDesc {
            parent: window,
            anchor: LogicalRect::new(LogicalPoint::new(90.0, 90.0), LogicalSize::new(20.0, 20.0)),
            placement: PopupPlacement::Below,
            input: PopupInput::Grab,
        },
    ));
    session.pump_until("the menu's first configure", |session| {
        session.size(menu).is_some()
    });
    session.map(menu);
    session.settle(Duration::from_millis(200));
    session.take_names();

    // A click on an empty output focuses it, and the suite opens every window
    // on the focused workspace; the guard puts the focus back however this
    // test ends.
    let _refocus = FirstOutputFocused;
    // On the empty second output: a grab ends on a click outside **every**
    // surface of the client. A click on the program's own window reaches that
    // window and leaves the grab alone, which is wlroots' rule and the
    // protocol's intent.
    input.move_to(
        OUTPUT_SIZE.width + SECOND_OUTPUT_SIZE.width / 2,
        SECOND_OUTPUT_SIZE.height / 2,
        LAYOUT_SIZE,
    );
    input.button(evdev::BTN_LEFT, true);
    input.button(evdev::BTN_LEFT, false);
    session.pump_until("the menu's dismissal", |session| {
        session
            .events
            .contains(&ShellEvent::CloseRequested { window: menu })
    });
    session
        .shell
        .reply_close_request(menu, CloseReply::Close)
        .expect("close");
    drop(input);
    session.shell.destroy_window(window).expect("destroy");
}

/// Escape on a grabbing popup: the popup hears the key, then a close request
/// it may answer `Keep` to, and the next Escape asks again.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn escape_on_a_grabbing_popup_is_delivered_then_asks_it_to_close() {
    let mut session = Session::open();
    let (window, input) = session.with_input("crcbl e2e escape owner");
    // A click inside the window: the input serial the grab quotes.
    input.move_to(100, 100, LAYOUT_SIZE);
    input.button(evdev::BTN_LEFT, true);
    input.button(evdev::BTN_LEFT, false);
    session.pump_until("the click", |session| {
        session
            .events
            .iter()
            .filter(|event| event.name() == "Button")
            .count()
            >= 2
    });

    let menu = session.create(&popup(
        "crcbl e2e escaped menu",
        LogicalSize::new(200.0, 100.0),
        PopupDesc {
            parent: window,
            anchor: LogicalRect::new(LogicalPoint::new(90.0, 90.0), LogicalSize::new(20.0, 20.0)),
            placement: PopupPlacement::Below,
            input: PopupInput::Grab,
        },
    ));
    session.pump_until("the menu's first configure", |session| {
        session.size(menu).is_some()
    });
    session.map(menu);
    session.settle(Duration::from_millis(200));
    session.take_names();

    let asked = |session: &Session| {
        session
            .events
            .iter()
            .filter(|event| **event == ShellEvent::CloseRequested { window: menu })
            .count()
    };
    input.tap(evdev::KEY_ESC);
    session.pump_until("the menu's dismissal", |session| asked(session) == 1);
    let escape = session
        .events
        .iter()
        .position(|event| {
            matches!(
                event,
                ShellEvent::Key {
                    window: target,
                    key_code: Some(KeyCode::Escape),
                    state: ButtonState::Pressed,
                    ..
                } if *target == menu
            )
        })
        .expect("the menu heard the Escape press");
    let request = session
        .events
        .iter()
        .position(|event| *event == ShellEvent::CloseRequested { window: menu })
        .expect("the request");
    assert!(
        escape < request,
        "the key comes first: {:?}",
        session.events
    );

    // Kept open, as a submenu backing out would be, and asked again.
    session
        .shell
        .reply_close_request(menu, CloseReply::Keep)
        .expect("keep");
    input.tap(evdev::KEY_ESC);
    session.pump_until("the second dismissal", |session| asked(session) == 2);
    session
        .shell
        .reply_close_request(menu, CloseReply::Close)
        .expect("close");
    drop(input);
    session.shell.destroy_window(window).expect("destroy");
}

/// lyr's dropdown: a grabbing popup opened from a bar that holds the keyboard
/// exclusively. xdg-shell gives a grabbing popup the keyboard, and with this
/// suite's virtual keyboard both sway and Hyprland do.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn a_grabbing_popup_takes_the_keyboard_from_its_exclusive_panel() {
    let mut session = Session::open();
    let size = LogicalSize::new(0.0, 30.0);
    let bar = session.create(&panel(
        "crcbl e2e exclusive bar with a dropdown",
        size,
        PanelDesc {
            anchor: PanelAnchor::TOP | PanelAnchor::LEFT | PanelAnchor::RIGHT,
            layer: PanelLayer::Top,
            keyboard: PanelKeyboard::Exclusive,
            ..PanelDesc::default()
        },
    ));
    session.pump_until("the panel's first configure", |session| {
        session.size(bar).is_some()
    });
    session.map(bar);
    let input = VirtualInput::attach(&*session.shell, bar).expect("virtual devices");
    session.pump_until("the panel to take the keyboard", |session| {
        session
            .shell
            .window_state(bar)
            .is_ok_and(|state| state.focused)
    });

    // A click on the bar: the input serial the grab quotes.
    let _refocus = FirstOutputFocused;
    input.move_to(OUTPUT_SIZE.width / 2, 15, LAYOUT_SIZE);
    input.button(evdev::BTN_LEFT, true);
    input.button(evdev::BTN_LEFT, false);
    session.pump_until("the click on the panel", |session| {
        session.events.iter().any(|event| {
            matches!(
                event,
                ShellEvent::Button {
                    window,
                    state: ButtonState::Released,
                    ..
                } if *window == bar
            )
        })
    });

    let dropdown = session.create(&popup(
        "crcbl e2e dropdown",
        LogicalSize::new(200.0, 100.0),
        PopupDesc {
            parent: bar,
            anchor: LogicalRect::new(LogicalPoint::new(800.0, 0.0), LogicalSize::new(120.0, 30.0)),
            placement: PopupPlacement::Below,
            input: PopupInput::Grab,
        },
    ));
    session.pump_until("the dropdown's first configure", |session| {
        session.size(dropdown).is_some()
    });
    session.map(dropdown);
    session.settle(Duration::from_millis(200));
    session.take_names();

    input.tap(evdev::KEY_A);
    session.pump_until("the key press", |session| {
        session.events.iter().any(|event| {
            matches!(
                event,
                ShellEvent::Key {
                    state: ButtonState::Pressed,
                    ..
                }
            )
        })
    });
    let heard: Vec<WindowId> = session
        .events
        .iter()
        .filter_map(|event| match event {
            ShellEvent::Key {
                window,
                state: ButtonState::Pressed,
                ..
            } => Some(*window),
            _ => None,
        })
        .collect();
    assert_eq!(
        heard,
        [dropdown],
        "the grabbing popup hears the key, not its bar: {:?}",
        session.events
    );

    drop(input);
    session.shell.destroy_window(bar).expect("destroy");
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

/// S14 on Wayland: a window's tree read and acted on over AT-SPI, the way Orca
/// would; see [`atspi`] for the reader and why it needs a private bus.
#[cfg(feature = "accesskit")]
#[path = "support/atspi.rs"]
mod atspi;

#[cfg(feature = "accesskit")]
#[test]
#[ignore = "needs a Wayland compositor and a private AT-SPI bus; run tests/run-wayland-e2e.sh"]
fn a_reader_presses_the_button_and_reads_the_field() {
    let bus = atspi::private_bus();
    let mut session = Session::open();
    assert!(session.shell.caps().contains(ShellCaps::ACCESSIBILITY));
    let window = session.create_mapped(&desc(atspi::WINDOW_LABEL, LogicalSize::new(320.0, 200.0)));
    let address = atspi::enable(&bus);
    session.pump_until("the reader's activation", |session| {
        session
            .events
            .iter()
            .any(|event| atspi::is_activation(event, window))
    });
    session
        .shell
        .update_accessibility(window, atspi::tree())
        .expect("a live window");
    let deadline = Instant::now() + WAIT;
    while let Err(error) = atspi::press_the_button(&address) {
        assert!(
            Instant::now() < deadline,
            "the reader never pressed: {error}"
        );
        session.pump();
        session.shell.wait_events(Some(Duration::from_millis(50)));
    }
    session.pump_until("the press as an action request", |session| {
        session
            .events
            .iter()
            .any(|event| atspi::is_press(event, window))
    });
    let deadline = Instant::now() + WAIT;
    let field = loop {
        match atspi::read_the_field(&address) {
            Ok(field) => break field,
            Err(error) => assert!(
                Instant::now() < deadline,
                "the reader never read the field: {error}"
            ),
        }
        session.pump();
        session.shell.wait_events(Some(Duration::from_millis(50)));
    };
    assert_eq!(
        field,
        (atspi::FIELD_TEXT.to_owned(), atspi::FIELD_CARET),
        "the reader hears the field's text, its caret in characters"
    );
    session.shell.destroy_window(window).expect("destroy");
}
