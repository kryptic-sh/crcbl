//! The X11 backend against a real X server.
//!
//! Run with `crates/crcbl-shell/tests/run-x11-e2e.sh`, which starts a private
//! headless `Xvfb` and turns these on. They are gated twice — behind the
//! `x11-e2e` feature *and* `#[ignore]` — so that
//! `cargo nextest run --workspace --all-features` stays green on a machine with
//! no display, which is every CI runner except the one job that launches one.
//! The harness fails when the suite reports zero tests run, which is the
//! counter-measure to `docs/process.md`'s "silently skipped e2e" trap.
//!
//! # What these are for
//!
//! `HeadlessShell` is a *model* of a window system, and the Wayland backend is
//! a second implementation of the same seam. These tests are the only thing
//! that can tell us where either is wrong about X11, so they assert against the
//! P0.4 contract rather than against the backend's own idea of itself, and they
//! go through [`crcbl_shell::open_backend`] and `dyn Shell` — no backend type is
//! named anywhere in this suite, exactly as a consumer would have it.
//!
//! # What "no window manager" means here, and why that is the default
//!
//! Bare `Xvfb` has no window manager, and on X11 that is not a degenerate case
//! — it is a genuine configuration, and it changes more behaviour than anything
//! else on this platform. The suite asserts what it implies rather than working
//! around it: no aspect-hint enforcement, no server-side decorations, no
//! reparenting, no focus policy, and a fullscreen request that is *made* and
//! never *honoured*. Several tests in this suite exist specifically to pin that down,
//! because the same code under a window manager behaves differently and a test
//! that hid the difference would be testing nothing.
//!
//! `run-x11-e2e.sh` documents the split and can start a window manager with
//! `CRCBL_E2E_X11_WM`; the tests read [`Session::has_window_manager`] rather
//! than assuming either way.

#![cfg(all(desktop_unix, feature = "x11-e2e"))]

use std::time::{
    Duration,
    Instant,
};

#[cfg(feature = "accesskit")]
use crcbl_shell::ShellCaps;
use crcbl_shell::x11_test_support::MAX_EVENTS_PER_PUMP;
use crcbl_shell::{
    ButtonState,
    CloseReply,
    LogicalPoint,
    LogicalRect,
    LogicalSize,
    PanelAnchor,
    PanelDesc,
    PanelKeyboard,
    PhysicalSize,
    PopupDesc,
    PopupInput,
    PopupPlacement,
    Reserve,
    ShellEvent,
    WindowDesc,
    WindowId,
    WindowRole,
};

use harness::{
    SCREEN,
    Session,
    WAIT,
    desc,
    keycode,
};

#[path = "x11_e2e/clipboard.rs"]
mod clipboard;
#[path = "x11_e2e/drag.rs"]
mod drag;
#[path = "x11_e2e/harness.rs"]
mod harness;
#[path = "x11_e2e/input.rs"]
mod input;
#[path = "x11_e2e/monitors.rs"]
mod monitors;
#[path = "x11_e2e/window.rs"]
mod window;

/// A burst past the per-pump cap does not leave `wait_events` asleep on events
/// that have already been decoded.
///
/// The backend drains the *socket* into libxcb's own event queue and stops at
/// [`MAX_EVENTS_PER_PUMP`]. Everything over the cap is then sitting in that
/// queue behind a descriptor with nothing readable on it — so a `wait_events`
/// that polls only the connection sleeps for its whole timeout with events
/// waiting, and an editor idling at zero frames per second does not see them
/// until the user does something else.
///
/// The setup is the case that actually produces it, and the round trip in the
/// middle is load-bearing rather than decoration. libxcb reads the socket a
/// buffer at a time, so a burst on its own leaves the remainder *on the
/// socket*, where a poll finds it and the backend is never caught out — with
/// the round trip taken out, an unfixed backend passes this test. What fills
/// the queue instead is a reply being waited for: libxcb queues every event it
/// reads on the way to one, and `create_window` ends in a `GetGeometry`.
///
/// The second half is what makes the first half mean anything: once the queue
/// is empty the same wait *does* sleep, so the quick return above was the cap
/// being noticed rather than a display that is merely chatty.
#[test]
#[ignore = "needs an X server; run tests/run-x11-e2e.sh"]
fn a_burst_past_the_pump_cap_does_not_leave_wait_events_asleep() {
    /// How far past the cap the burst goes. Anything over one is enough; this
    /// is wide enough that the arrival of an unrelated event cannot close the
    /// gap.
    const OVER_CAP: usize = 64;
    /// What a wait on a quiet descriptor costs. Long enough that a backend
    /// which sleeps through it cannot be mistaken for a slow runner.
    const SLEEP: Duration = Duration::from_secs(2);
    /// The control wait: short enough to keep the test quick, long enough to be
    /// far outside the cost of the call itself.
    const CONTROL: Duration = Duration::from_millis(400);

    let mut session = Session::open();
    let window = session.window(&desc("burst"));
    session.settle();
    let xid = session.xid(window);

    session.peer.burst(xid, MAX_EVENTS_PER_PUMP + OVER_CAP);
    let probe = session
        .shell
        .create_window(&WindowDesc {
            visible: false,
            ..desc("burst probe")
        })
        .expect("create_window");
    session.windows.push(probe);

    // Interprets the cap and leaves the rest in libxcb's queue, with nothing
    // left on the socket for a poll to find.
    session.pump();

    let started = Instant::now();
    session.shell.wait_events(Some(SLEEP));
    let waited = started.elapsed();
    assert!(
        waited < SLEEP / 4,
        "wait_events slept {waited:?} of {SLEEP:?} with more than a pump's \
         worth of events already decoded"
    );

    // And now the control. The remainder is interpreted, the display is quiet,
    // and the same call sleeps — which is what says the return above came from
    // the events that were pending and not from a descriptor that is readable
    // whatever happens.
    session.settle();
    let started = Instant::now();
    session.shell.wait_events(Some(CONTROL));
    let waited = started.elapsed();
    assert!(
        waited >= CONTROL / 2,
        "with nothing pending, wait_events returned after {waited:?} of \
         {CONTROL:?} — the quick return above proves nothing"
    );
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
#[ignore = "needs an X server; run tests/run-x11-e2e.sh"]
fn a_waker_ends_a_wait_from_another_thread_and_rings_coalesce() {
    let mut session = Session::open();
    let waker = session.shell.waker().expect("X11 has a waker");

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

/// S14 on X11: the same reader as the Wayland suite's, over the same AT-SPI.
/// Xvfb has no session bus of its own, so this one is a private bus as well;
/// see [`atspi`].
#[cfg(feature = "accesskit")]
#[path = "support/atspi.rs"]
mod atspi;

#[cfg(feature = "accesskit")]
#[test]
#[ignore = "needs an X server and a private AT-SPI bus; run tests/run-x11-e2e.sh"]
fn a_reader_presses_the_button_and_reads_the_field() {
    let bus = atspi::private_bus();
    let mut session = Session::open();
    assert!(session.shell.caps().contains(ShellCaps::ACCESSIBILITY));
    let window = session.window(&desc(atspi::WINDOW_LABEL));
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

// ---------------------------------------------------------------------------
// Popups
// ---------------------------------------------------------------------------

/// A popup's size, in logical units: Xvfb's scale is one, so pixels too.
const POPUP: LogicalSize = LogicalSize::new(100.0, 50.0);

/// The anchor the popup tests place against: a 30x10 button at (10, 20) in
/// the parent.
const BUTTON: LogicalRect =
    LogicalRect::new(LogicalPoint::new(10.0, 20.0), LogicalSize::new(30.0, 10.0));

impl Session {
    /// A popup of `parent`, configured, and its origin on the root.
    fn popup(
        &mut self,
        parent: WindowId,
        anchor: LogicalRect,
        placement: PopupPlacement,
        input: PopupInput,
    ) -> (WindowId, (i16, i16)) {
        let window = self.window(&WindowDesc {
            title: "popup",
            app_id: "sh.kryptic.crcbl.e2e",
            size: POPUP,
            role: WindowRole::Popup(PopupDesc {
                parent,
                anchor,
                placement,
                input,
            }),
            ..WindowDesc::default()
        });
        let origin = self
            .peer
            .window_origin(self.xid(window))
            .expect("the popup is on the root");
        (window, origin)
    }

    /// Whether a `CloseRequested` for `window` has arrived.
    fn close_requested(&self, window: WindowId) -> bool {
        self.events
            .iter()
            .any(|event| matches!(event, ShellEvent::CloseRequested { window: w } if *w == window))
    }
}

/// **A popup opens on its side of the anchor, and flips when that side is
/// off the screen**: below a button its left edge is the button's and its top
/// the button's bottom; against the screen's bottom it opens above instead.
#[test]
#[ignore = "needs an X server; run tests/run-x11-e2e.sh"]
fn a_popup_opens_against_its_anchor_and_flips_at_the_screen_edge() {
    let mut session = Session::open();
    let parent = session.window(&desc("popup parent"));
    let (x, y) = session.point_in(parent, 0, 0);

    let (_, below) = session.popup(parent, BUTTON, PopupPlacement::Below, PopupInput::Pointer);
    assert_eq!(
        below,
        (x + 10, y + 30),
        "under the button, left edges aligned"
    );

    // A button whose bottom is ten pixels above the screen's: the popup does
    // not fit below it, so it opens above.
    let top = f64::from(i32::try_from(SCREEN.height).unwrap() - 20 - i32::from(y));
    let low = LogicalRect::new(LogicalPoint::new(10.0, top), BUTTON.size);
    let (_, flipped) = session.popup(parent, low, PopupPlacement::Below, PopupInput::Pointer);
    let button_top = y + i16::try_from(top as i32).unwrap();
    assert_eq!(
        flipped,
        (x + 10, button_top - 50),
        "above the button instead"
    );
}

/// **A grabbing popup takes the keyboard and the pointer**: `Escape` arrives
/// as its key and then asks it to close; a click inside it is its own; and a
/// click outside it asks it to close and is no window's press.
#[test]
#[ignore = "needs an X server; run tests/run-x11-e2e.sh"]
fn a_grabbing_popup_closes_on_escape_and_on_a_click_outside() {
    let mut session = Session::open();
    let parent = session.window(&desc("menu parent"));
    let (x, y) = session.point_in(parent, 0, 0);
    let (menu, origin) = session.popup(parent, BUTTON, PopupPlacement::Below, PopupInput::Grab);
    session.settle();
    session.events.clear();

    session.peer.key(keycode::ESCAPE, true);
    session.peer.key(keycode::ESCAPE, false);
    session.pump_until("Escape to ask the menu to close", |session| {
        session.close_requested(menu)
    });
    let escape = session.events.iter().position(|event| {
        matches!(event, ShellEvent::Key { window, state: ButtonState::Pressed, .. } if *window == menu)
    });
    let close = session
        .events
        .iter()
        .position(|event| matches!(event, ShellEvent::CloseRequested { .. }));
    assert!(
        escape.is_some() && escape < close,
        "the menu hears Escape, then the request: {:?}",
        session.names()
    );
    session
        .shell
        .reply_close_request(menu, CloseReply::Keep)
        .expect("kept open");
    session.events.clear();

    session.peer.motion(origin.0 + 20, origin.1 + 20);
    session.peer.button(1, true);
    session.peer.button(1, false);
    session.pump_until("the click on the menu", |session| {
        session.events.iter().any(|event| {
            matches!(event, ShellEvent::Button { window, state: ButtonState::Released, .. } if *window == menu)
        })
    });
    assert!(
        !session.close_requested(menu),
        "a click inside keeps it open"
    );
    session.events.clear();

    session.peer.motion(x + 300, y + 300);
    session.peer.button(1, true);
    session.peer.button(1, false);
    session.pump_until("the click outside to ask the menu to close", |session| {
        session.close_requested(menu)
    });
    session.settle();
    assert!(
        !session
            .events
            .iter()
            .any(|event| matches!(event, ShellEvent::Button { .. })),
        "the dismissing click is no window's press: {:?}",
        session.names()
    );
}

/// **A passthrough popup takes no pointer**: motion over it is the parent's,
/// as a tooltip's bar keeps the hover.
#[test]
#[ignore = "needs an X server; run tests/run-x11-e2e.sh"]
fn a_passthrough_popup_leaves_the_pointer_to_the_window_beneath() {
    let mut session = Session::open();
    let parent = session.window(&desc("tooltip parent"));
    let (tooltip, origin) = session.popup(
        parent,
        BUTTON,
        PopupPlacement::Below,
        PopupInput::Passthrough,
    );
    session.settle();
    session.events.clear();

    session.peer.motion(origin.0 + 20, origin.1 + 20);
    session.peer.motion(origin.0 + 30, origin.1 + 25);
    session.pump_until("motion over the tooltip", |session| {
        session
            .events
            .iter()
            .any(|event| matches!(event, ShellEvent::PointerMotion { .. }))
    });
    assert!(
        session.events.iter().all(|event| match event {
            ShellEvent::PointerMotion { window, .. } => *window == parent,
            _ => true,
        }),
        "every motion is the parent's"
    );
    assert!(
        !session.events.iter().any(|event| matches!(
            event,
            ShellEvent::PointerFocus { window, entered: true, .. } if *window == tooltip
        )),
        "the pointer never enters the tooltip"
    );
}

/// **A popup moves when repositioned, and goes with its parent**: the new
/// anchor places it anew, and destroying the parent reports the popup
/// destroyed first.
#[test]
#[ignore = "needs an X server; run tests/run-x11-e2e.sh"]
fn a_popup_follows_a_new_anchor_and_goes_with_its_parent() {
    let mut session = Session::open();
    let parent = session.window(&desc("calendar parent"));
    let (x, y) = session.point_in(parent, 0, 0);
    let (calendar, _) = session.popup(parent, BUTTON, PopupPlacement::Below, PopupInput::Pointer);

    let moved = LogicalRect::new(LogicalPoint::new(200.0, 40.0), BUTTON.size);
    session
        .shell
        .reposition_popup(calendar, moved, LogicalSize::new(120.0, 60.0))
        .expect("a popup repositions");
    let xid = session.xid(calendar);
    session.pump_until("the popup at its new anchor", |session| {
        session.peer.window_origin(xid) == Some((x + 200, y + 50))
    });
    session.pump_until("the popup's new size", |session| {
        session
            .shell
            .window_state(calendar)
            .is_ok_and(|state| state.size() == Some(PhysicalSize::new(120, 60)))
    });
    assert!(
        session
            .shell
            .reposition_popup(parent, moved, POPUP)
            .is_err(),
        "only a popup repositions"
    );

    session.events.clear();
    session
        .shell
        .destroy_window(parent)
        .expect("destroy the parent");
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
        [calendar, parent],
        "the popup first, then its parent"
    );
    assert!(
        session.shell.window_state(calendar).is_err(),
        "the popup is gone"
    );
}

// ---------------------------------------------------------------------------
// Panels
// ---------------------------------------------------------------------------

/// A bar across the top of the screen: 30 high, as wide as the monitor.
const ACROSS_THE_TOP: PanelAnchor = PanelAnchor::TOP
    .union(PanelAnchor::LEFT)
    .union(PanelAnchor::RIGHT);

impl Session {
    /// A panel of logical `size`, configured.
    fn panel(&mut self, title: &str, size: LogicalSize, panel: PanelDesc<'_>) -> WindowId {
        self.window(&WindowDesc {
            title,
            app_id: "sh.kryptic.crcbl.e2e",
            size,
            role: WindowRole::Panel(panel),
            ..WindowDesc::default()
        })
    }

    /// The top of the window manager's work area, from `_NET_WORKAREA`.
    fn work_area_top(&mut self) -> Option<u32> {
        let root = self.peer.root();
        let bytes = self.peer.window_property(root, "_NET_WORKAREA")?;
        let word = bytes.get(4..8)?;
        Some(u32::from_ne_bytes([word[0], word[1], word[2], word[3]]))
    }

    /// The window's size as the app was told it.
    fn size_of(&self, window: WindowId) -> Option<PhysicalSize> {
        self.shell.window_state(window).ok()?.size()
    }
}

/// **A bar is a dock window on its edge, as wide as its monitor**, and under
/// a window manager it reserves that edge: the work area starts below it,
/// a non-reserving panel opened after it is placed clear of it, and when
/// the bar goes the work area comes back and that panel moves up again.
#[test]
#[ignore = "needs an X server; run tests/run-x11-e2e.sh"]
fn a_bar_sits_on_its_edge_and_reserves_it_under_a_window_manager() {
    let mut session = Session::open();
    let bar = session.panel(
        "bar",
        LogicalSize::new(0.0, 30.0),
        PanelDesc {
            anchor: ACROSS_THE_TOP,
            reserve: Reserve::OwnExtent,
            ..PanelDesc::default()
        },
    );
    let xid = session.xid(bar);
    assert_eq!(
        session.size_of(bar),
        Some(PhysicalSize::new(SCREEN.width, 30))
    );
    session.pump_until("the bar at the top-left", |session| {
        session.peer.window_origin(xid) == Some((0, 0))
    });
    let dock = session.peer.atom("_NET_WM_WINDOW_TYPE_DOCK");
    assert_eq!(
        session.peer.window_property(xid, "_NET_WM_WINDOW_TYPE"),
        Some(dock.to_ne_bytes().to_vec()),
        "a dock"
    );
    if !session.has_window_manager() {
        return;
    }

    let root = session.peer.root();
    let listed = |session: &mut Session, xid: u32| {
        session
            .peer
            .window_property(root, "_NET_CLIENT_LIST")
            .unwrap_or_default()
            .as_chunks::<4>()
            .0
            .iter()
            .any(|word| u32::from_ne_bytes(*word) == xid)
    };
    session.pump_until("the window manager to manage the bar", |session| {
        listed(session, xid)
    });
    session.pump_until_reporting(
        "the work area to start below the bar",
        |session| session.work_area_top() == Some(30),
        |session| {
            format!(
                "; _NET_WORKAREA {:?}, the bar's strut {:?} and desktop {:?}",
                session.peer.window_property(root, "_NET_WORKAREA"),
                session.peer.window_property(xid, "_NET_WM_STRUT_PARTIAL"),
                session.peer.window_property(xid, "_NET_WM_DESKTOP"),
            )
        },
    );
    let strip = session.panel(
        "strip",
        LogicalSize::new(0.0, 20.0),
        PanelDesc {
            anchor: ACROSS_THE_TOP,
            ..PanelDesc::default()
        },
    );
    let strip_xid = session.xid(strip);
    session.pump_until("the strip below the bar", |session| {
        session.peer.window_origin(strip_xid) == Some((0, 30))
    });

    session.shell.destroy_window(bar).expect("destroy the bar");
    session.pump_until("the work area back and the strip moved up", |session| {
        session.work_area_top() == Some(0) && session.peer.window_origin(strip_xid) == Some((0, 0))
    });
}

/// **`set_panel` resizes a panel in place**: the same window, a new size.
#[test]
#[ignore = "needs an X server; run tests/run-x11-e2e.sh"]
fn a_panel_is_resized_in_place() {
    let mut session = Session::open();
    let bar_desc = PanelDesc {
        anchor: ACROSS_THE_TOP,
        reserve: Reserve::IgnoreOthers,
        ..PanelDesc::default()
    };
    let bar = session.panel("growing bar", LogicalSize::new(0.0, 30.0), bar_desc);
    let xid = session.xid(bar);
    session
        .shell
        .set_panel(bar, LogicalSize::new(0.0, 60.0), &bar_desc)
        .expect("set_panel");
    session.pump_until("the bar at its new height", |session| {
        session.size_of(bar) == Some(PhysicalSize::new(SCREEN.width, 60))
    });
    assert_eq!(session.xid(bar), xid, "the same window");
    let window = session.window(&desc("not a panel"));
    assert!(
        session
            .shell
            .set_panel(window, LogicalSize::new(0.0, 60.0), &bar_desc)
            .is_err(),
        "only a panel takes set_panel"
    );
}

/// **An `Exclusive` panel takes the keyboard when it maps**, and its keys
/// are its own: a launcher typed into the moment it opens.
#[test]
#[ignore = "needs an X server; run tests/run-x11-e2e.sh"]
fn an_exclusive_panel_takes_the_keyboard_when_it_maps() {
    let mut session = Session::open();
    let launcher = session.panel(
        "launcher",
        LogicalSize::new(400.0, 300.0),
        PanelDesc {
            keyboard: PanelKeyboard::Exclusive,
            ..PanelDesc::default()
        },
    );
    session.pump_until("the launcher to have the keyboard", |session| {
        session.events.iter().any(|event| {
            matches!(event, ShellEvent::Focus { window, focused: true } if *window == launcher)
        })
    });
    session.events.clear();
    session.peer.key(keycode::A, true);
    session.peer.key(keycode::A, false);
    session.pump_until("the key on the launcher", |session| {
        session
            .events
            .iter()
            .any(|event| matches!(event, ShellEvent::Key { window, .. } if *window == launcher))
    });
}
