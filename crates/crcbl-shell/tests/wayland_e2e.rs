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
//! named anywhere below, exactly as a consumer would have it.

#![cfg(all(desktop_unix, feature = "wayland-e2e"))]
use std::time::{
    Duration,
    Instant,
};

use crcbl_shell::wayland_test_support::{
    DragSource,
    GlobalHotplug,
    InputMethod,
    MAX_PENDING_CLIPBOARD_WRITES,
    VirtualInput,
    key_releases_dispatched,
};
use crcbl_shell::{
    ButtonState,
    CloseReply,
    CursorIcon,
    DisplayMode,
    KeyCode,
    Keysym,
    LogicalPoint,
    LogicalRect,
    LogicalSize,
    Margins,
    Modifiers,
    MonitorInfo,
    PanelAnchor,
    PanelDesc,
    PanelKeyboard,
    PanelLayer,
    PhysicalRect,
    PhysicalSize,
    PointerButton,
    PointerMode,
    PopupDesc,
    PopupInput,
    PopupPlacement,
    Reserve,
    ScrollDelta,
    Shell,
    ShellBackend,
    ShellCaps,
    ShellError,
    ShellEvent,
    SizeConstraints,
    SurfaceTarget,
    TextPurpose,
    WindowDesc,
    WindowId,
    WindowRole,
};

/// evdev codes, from `linux/input-event-codes.h`. Spelled out rather than
/// imported so the test states the number the wire actually carries.
mod evdev {
    pub const KEY_A: u32 = 30;
    pub const KEY_E: u32 = 18;
    pub const KEY_APOSTROPHE: u32 = 40;
    pub const KEY_LEFTSHIFT: u32 = 42;
    pub const KEY_CAPSLOCK: u32 = 58;
    pub const KEY_ESC: u32 = 1;
    pub const BTN_LEFT: u32 = 0x110;
    pub const BTN_SIDE: u32 = 0x113;
}

/// How long any single wait may take before the test fails.
///
/// Generous for a cold CI runner and still far inside nextest's 60s
/// `slow-timeout`, so a hang is reported by this file — naming what it was
/// waiting for and what it saw — rather than by a SIGKILL with no context.
const WAIT: Duration = Duration::from_secs(10);

/// The most any single [`Session::pump`] may take before the frame loop is
/// judged to have blocked.
///
/// **Not a performance budget**, and it cannot be one: under contention this
/// process can be descheduled in the middle of a `pump` for as long as the
/// scheduler likes, and that says nothing whatever about the backend. What it
/// still catches is the failure it was written for — a `pump` that *waits on a
/// peer* is not late by a scheduling quantum, it is late by the whole
/// conversation: the stalled-transfer deadline, or every pipe-full of a 512 KiB
/// paste.
///
/// The same constant, for the same reasons, as the X11 suite's `SLOWEST_PUMP`;
/// the two backends must not disagree about what "the loop kept running" means.
const SLOWEST_PUMP: Duration = Duration::from_millis(1_500);

/// The `app_id` the sway config matches on to float the window. Changing it
/// here without changing `wayland-e2e-sway.conf` makes the borderless test
/// vacuous, since a tiled window already fills the output.
const APP_ID: &str = "sh.kryptic.crcbl.e2e";

/// The first output declared in `wayland-e2e-sway.conf`, which is the one the
/// focused workspace is pinned to and therefore the one every window opens on.
const OUTPUT_SIZE: PhysicalSize = PhysicalSize::new(1920, 1080);

/// The name of that output. Positions in `monitors()` are the compositor's
/// order, not the config's, so a test that wants a *particular* display asks
/// for it by name.
const OUTPUT_NAME: &str = "HEADLESS-1";

/// The second output, deliberately a different size — see the config for why.
const SECOND_OUTPUT_SIZE: PhysicalSize = PhysicalSize::new(1280, 720);

/// Its name.
const SECOND_OUTPUT_NAME: &str = "HEADLESS-2";

/// Where the second output starts, which is the first one's width.
const SECOND_OUTPUT_X: i32 = 1920;

/// The two outputs side by side, which is the space an absolute pointer motion
/// is expressed in — **not** one output's size. See
/// [`VirtualInput::move_to`](crcbl_shell::wayland_test_support::VirtualInput).
const LAYOUT_SIZE: PhysicalSize = PhysicalSize::new(
    OUTPUT_SIZE.width + SECOND_OUTPUT_SIZE.width,
    OUTPUT_SIZE.height,
);

/// A shell plus the events it has produced, with a polling helper.
struct Session {
    shell: Box<dyn Shell>,
    events: Vec<ShellEvent>,
    /// The longest any single [`pump`](Self::pump) has taken.
    ///
    /// `Shell::pump` promises to be finite and non-blocking, and the clipboard
    /// is the first thing in this backend that could break that promise — it
    /// reads a pipe another application writes. Recording it here means every
    /// test that pastes is also a test that the frame loop kept running.
    slowest_pump: Duration,
    /// The windows [`map`](Self::map) gave a buffer, which every resize maps
    /// again at the new size — what a client that draws does, and what the
    /// backend leaves the commit of a resized surface on screen to.
    mapped: Vec<WindowId>,
}

impl Session {
    fn open() -> Self {
        let shell = crcbl_shell::open_backend(ShellBackend::Wayland)
            .expect("the harness exported WAYLAND_DISPLAY for a live compositor");
        assert_eq!(shell.backend(), ShellBackend::Wayland);
        // The cursor stays where the last test left it, so the next window to
        // cover that spot would hear an enter there before its own test moved
        // anywhere. Parked in the far corner of the second output, which no
        // test aims at: sway enters on a virtual pointer's motion regardless,
        // and Hyprland sends no `wl_pointer.enter` for a motion to where the
        // cursor already is.
        let (x, y) = (
            OUTPUT_SIZE.width + SECOND_OUTPUT_SIZE.width - 1,
            SECOND_OUTPUT_SIZE.height - 1,
        );
        match compositor() {
            Compositor::Sway => assert!(
                swaymsg(&["seat", "-", "cursor", "set", &x.to_string(), &y.to_string()]),
                "sway parks the cursor"
            ),
            Compositor::Hyprland => {
                assert!(
                    hyprctl_eval(&format!(
                        "hl.dispatch(hl.dsp.cursor.move({{ x = {x}, y = {y} }}))"
                    )),
                    "Hyprland parks the cursor"
                );
                assert!(wm_focus_first_output(), "Hyprland focuses the first output");
            }
        }
        Self {
            shell,
            events: Vec::new(),
            slowest_pump: Duration::ZERO,
            mapped: Vec::new(),
        }
    }

    fn pump(&mut self) {
        let started = Instant::now();
        let events = &mut self.events;
        let first = events.len();
        self.shell.pump(&mut |event| events.push(event));
        self.slowest_pump = self.slowest_pump.max(started.elapsed());
        // A resized window draws again at its new size, as a client does:
        // the backend leaves the commit of a resized surface on screen to
        // the next frame, so a window nothing redraws would never take it.
        let resized: Vec<WindowId> = self.events[first..]
            .iter()
            .filter_map(|event| match event {
                ShellEvent::Resized { window, .. }
                | ShellEvent::ScaleFactorChanged { window, .. } => Some(*window),
                _ => None,
            })
            .filter(|window| self.mapped.contains(window))
            .collect();
        for window in resized {
            match crcbl_shell::wayland_test_support::map_window(&*self.shell, window) {
                // A window destroyed since its resize has nothing to draw.
                Ok(()) | Err(ShellError::InvalidWindow { .. }) => {}
                Err(error) => panic!("drawing a resized window again: {error}"),
            }
        }
    }

    /// Gives `window` a buffer, and again at each new size; see
    /// [`mapped`](Self::mapped).
    fn map(&mut self, window: WindowId) {
        crcbl_shell::wayland_test_support::map_window(&*self.shell, window).expect("map");
        if !self.mapped.contains(&window) {
            self.mapped.push(window);
        }
    }

    /// Pumps until `ready`, or fails naming what never happened.
    ///
    /// A deadline and a poll, never a fixed sleep: `docs/process.md`
    /// makes that the rule for anything asynchronous, and a compositor
    /// handshake is the asynchronous case the rule was written for.
    fn pump_until(&mut self, what: &str, ready: impl Fn(&Self) -> bool) {
        let deadline = Instant::now() + WAIT;
        loop {
            self.pump();
            if ready(self) {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "timed out after {WAIT:?} waiting for {what}; events so far: {:?}; keys: {:?}",
                self.names(),
                self.keys()
            );
            // Also exercises `ShellCaps::EVENT_WAIT`: a backend that claims it
            // and does not block would spin this loop, and one that blocks
            // forever would never reach the deadline check.
            self.shell.wait_events(Some(Duration::from_millis(20)));
        }
    }

    fn names(&self) -> Vec<&'static str> {
        self.events.iter().map(ShellEvent::name).collect()
    }

    fn take_names(&mut self) -> Vec<&'static str> {
        let names = self.names();
        self.events.clear();
        names
    }

    fn size(&self, window: WindowId) -> Option<PhysicalSize> {
        self.shell.window_state(window).expect("live window").size()
    }

    /// The monitor the compositor calls `name`.
    ///
    /// **By name, never by index.** `monitors()` is in the order the compositor
    /// advertised its outputs, which is not the order the config declares them:
    /// with two `HEADLESS` outputs, `monitors()[0]` is the second one. A test
    /// that indexed was reading whichever display sway happened to bind first.
    fn monitor_named(&self, name: &str) -> &MonitorInfo {
        self.shell
            .monitors()
            .iter()
            .find(|monitor| monitor.name == name)
            .unwrap_or_else(|| panic!("the config declares an output called {name}"))
    }

    fn create(&mut self, desc: &WindowDesc<'_>) -> WindowId {
        self.shell.create_window(desc).expect("create_window")
    }

    /// Creates a window, waits for the first configure, and maps it.
    ///
    /// Mapping is what puts the window in the compositor's tree, and everything
    /// downstream — a compositor-chosen size, a fullscreen configure, a user
    /// resize, a close request — depends on it. See
    /// [`crcbl_shell::wayland_test_support`] for why the shell itself must not
    /// do this.
    fn create_mapped(&mut self, desc: &WindowDesc<'_>) -> WindowId {
        let window = self.create(desc);
        self.pump_until("the first configure", |session| {
            session.size(window).is_some()
        });
        self.map(window);
        // The compositor answers a newly mapped surface with a configure of its
        // own; wait for the exchange to settle so later assertions are not
        // racing it.
        let settled = Instant::now() + Duration::from_millis(500);
        while Instant::now() < settled {
            self.pump();
            self.shell.wait_events(Some(Duration::from_millis(20)));
        }
        window
    }
}

fn desc<'a>(title: &'a str, size: LogicalSize) -> WindowDesc<'a> {
    WindowDesc {
        title,
        app_id: APP_ID,
        size,
        ..WindowDesc::default()
    }
}

/// Which compositor the harness started: `CRCBL_E2E_COMPOSITOR`, `sway` when
/// unset. See `tests/run-wayland-e2e.sh`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Compositor {
    Sway,
    Hyprland,
}

fn compositor() -> Compositor {
    match std::env::var("CRCBL_E2E_COMPOSITOR").as_deref() {
        Err(_) | Ok("sway") => Compositor::Sway,
        Ok("hyprland") => Compositor::Hyprland,
        Ok(other) => panic!("CRCBL_E2E_COMPOSITOR={other:?} names no compositor this suite drives"),
    }
}

/// Talks to sway's IPC, so a test can make the *compositor* do something.
///
/// Nothing in `xdg-shell` lets a client resize itself or ask to be closed, so
/// the only way to test either against a real window manager is to drive the
/// window manager. Returns `false` when `swaymsg` is unavailable or the command
/// failed, which the callers turn into an explicit skip rather than a silent
/// pass. The `wm_` functions below are what a test calls; this is their sway
/// half, and called directly only by the tests that read something only sway
/// has.
fn swaymsg(args: &[&str]) -> bool {
    crcbl_spawn::command("swaymsg")
        .args(args)
        .output()
        .is_ok_and(|output| output.status.success())
}

/// Runs a Lua chunk in the harness's Hyprland, the half of the `wm_` functions
/// for it. `hyprctl eval` answers `ok` for a chunk that ran and a `warning:` or
/// `error:` line for one that failed (a window selector matching nothing is a
/// warning), so anything but `ok` is a failure.
fn hyprctl_eval(lua: &str) -> bool {
    crcbl_spawn::command("hyprctl")
        .args(["eval", lua])
        .output()
        .is_ok_and(|output| output.status.success() && output.stdout.trim_ascii() == b"ok")
}

/// The anchored, dot-escaped regular expression naming exactly `app_id`. Both
/// compositors match window criteria as unanchored regular expressions, so a
/// bare `sh.kryptic.crcbl.e2e` also matches `sh.kryptic.crcbl.e2e.peer`, and
/// acting on "either of the two windows" is not a test, it is a coin flip.
fn app_id_pattern(app_id: &str) -> String {
    format!("^{}$", app_id.replace('.', "\\."))
}

/// A sway criteria block, or a Hyprland window selector, for `app_id`.
fn sway_criteria(app_id: &str) -> String {
    format!("[app_id=\"{}\"]", app_id_pattern(app_id))
}

fn hyprland_window(app_id: &str) -> String {
    format!("class:{}", app_id_pattern(app_id).replace('\\', "\\\\"))
}

/// Whether the window manager has `app_id`'s window in its tree: a mapped
/// toplevel is, an unmapped one is not.
fn wm_manages(app_id: &str) -> bool {
    match compositor() {
        Compositor::Sway => swaymsg(&[&sway_criteria(app_id), "border", "none"]),
        Compositor::Hyprland => crcbl_spawn::command("hyprctl")
            .args(["clients", "-j"])
            .output()
            .is_ok_and(|output| {
                String::from_utf8_lossy(&output.stdout)
                    .contains(&format!("\"class\": \"{app_id}\""))
            }),
    }
}

/// Fullscreens `app_id`'s window, or takes it out of fullscreen, from outside.
fn wm_fullscreen(app_id: &str, on: bool) -> bool {
    match compositor() {
        Compositor::Sway => swaymsg(&[
            &sway_criteria(app_id),
            "fullscreen",
            if on { "enable" } else { "disable" },
        ]),
        Compositor::Hyprland => hyprctl_eval(&format!(
            "hl.dispatch(hl.dsp.window.fullscreen({{ mode = 'fullscreen', action = '{}', window = '{}' }}))",
            if on { "set" } else { "unset" },
            hyprland_window(app_id),
        )),
    }
}

/// Resizes `app_id`'s floating window from outside.
fn wm_resize(app_id: &str, width: u32, height: u32) -> bool {
    match compositor() {
        Compositor::Sway => swaymsg(&[
            &sway_criteria(app_id),
            "resize",
            "set",
            "width",
            &width.to_string(),
            "px",
            "height",
            &height.to_string(),
            "px",
        ]),
        Compositor::Hyprland => hyprctl_eval(&format!(
            "hl.dispatch(hl.dsp.window.resize({{ x = {width}, y = {height}, window = '{}' }}))",
            hyprland_window(app_id),
        )),
    }
}

/// Asks `app_id`'s window to close, as a user closing it would:
/// `xdg_toplevel.close`, on both compositors.
fn wm_close(app_id: &str) -> bool {
    match compositor() {
        Compositor::Sway => swaymsg(&[&sway_criteria(app_id), "kill"]),
        Compositor::Hyprland => hyprctl_eval(&format!(
            "hl.dispatch(hl.dsp.window.close({{ window = '{}' }}))",
            hyprland_window(app_id),
        )),
    }
}

/// Gives `app_id`'s window the keyboard.
fn wm_focus(app_id: &str) -> bool {
    match compositor() {
        Compositor::Sway => swaymsg(&[&sway_criteria(app_id), "focus"]),
        Compositor::Hyprland => hyprctl_eval(&format!(
            "hl.dispatch(hl.dsp.focus({{ window = '{}' }}))",
            hyprland_window(app_id),
        )),
    }
}

/// Powers an output off or on (DPMS).
fn wm_output_power(output: &str, on: bool) -> bool {
    let state = if on { "on" } else { "off" };
    match compositor() {
        Compositor::Sway => swaymsg(&["output", output, "power", state]),
        Compositor::Hyprland => hyprctl_eval(&format!(
            "hl.dispatch(hl.dsp.dpms({{ action = '{state}', monitor = '{output}' }}))"
        )),
    }
}

/// Hyprland's `hl.monitor` for one of the harness's two outputs, which it
/// creates at sway's sizes and positions so the suite's layout constants hold.
fn hyprland_monitor(output: &str, extra: &str) -> String {
    let (size, x) = if output == SECOND_OUTPUT_NAME {
        (SECOND_OUTPUT_SIZE, OUTPUT_SIZE.width)
    } else {
        (OUTPUT_SIZE, 0)
    };
    format!(
        "hl.monitor({{ output = '{output}', mode = '{}x{}@60', position = '{x}x0'{extra} }})",
        size.width, size.height,
    )
}

/// Sets an output's scale.
fn wm_output_scale(output: &str, scale: &str) -> bool {
    match compositor() {
        Compositor::Sway => swaymsg(&["output", output, "scale", scale]),
        Compositor::Hyprland => {
            hyprctl_eval(&hyprland_monitor(output, &format!(", scale = {scale}")))
        }
    }
}

/// Enables or disables an output, which a client sees as the output being
/// plugged in or unplugged.
fn wm_output_enabled(output: &str, on: bool) -> bool {
    match compositor() {
        Compositor::Sway => swaymsg(&["output", output, if on { "enable" } else { "disable" }]),
        // Hyprland merges a monitor rule into the output's last one, so the
        // `disabled = true` below stays until a rule says otherwise.
        Compositor::Hyprland if on => {
            hyprctl_eval(&hyprland_monitor(output, ", disabled = false, scale = 1"))
        }
        Compositor::Hyprland => hyprctl_eval(&format!(
            "hl.monitor({{ output = '{output}', disabled = true }})"
        )),
    }
}

/// Focuses the first output, where the suite opens every window.
fn wm_focus_first_output() -> bool {
    match compositor() {
        Compositor::Sway => swaymsg(&["workspace", "1"]),
        Compositor::Hyprland => hyprctl_eval(&format!(
            "hl.dispatch(hl.dsp.focus({{ monitor = '{OUTPUT_NAME}' }}))"
        )),
    }
}

/// Waits, for [`WAIT`] at most, until a new client of the compositor lists the
/// output `name` as `restored` accepts it, which is what the next test will
/// see. A restore that never shows is a panic, or a line on stderr when the
/// test is already panicking.
fn wait_for_output(name: &str, restored: impl Fn(&MonitorInfo) -> bool) {
    let deadline = Instant::now() + WAIT;
    loop {
        let listed = crcbl_shell::open_backend(ShellBackend::Wayland).is_ok_and(|shell| {
            shell
                .monitors()
                .iter()
                .any(|monitor| monitor.name == name && restored(monitor))
        });
        if listed {
            return;
        }
        if Instant::now() >= deadline {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let message = format!(
        "{name} was not restored {WAIT:?} after the test changed it; every later \
         test sees the wrong outputs"
    );
    if std::thread::panicking() {
        eprintln!("{message}");
    } else {
        panic!("{message}");
    }
}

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

// ---------------------------------------------------------------------------
// P0.5b — input, driven through the compositor by virtual devices
// ---------------------------------------------------------------------------

impl Session {
    /// A mapped, fullscreen, focused window plus a keyboard and mouse on the
    /// seat.
    ///
    /// Fullscreen because the pointer has to land *somewhere*: a floating
    /// window is placed wherever sway feels like, and a test that moved the
    /// cursor to the middle of the output and hoped would be a flake. A
    /// borderless window covers the output, so the centre is always inside it.
    fn with_input(&mut self, title: &str) -> (WindowId, VirtualInput) {
        self.with_input_desc(&desc(title, LogicalSize::new(640.0, 360.0)))
    }

    /// [`with_input`](Self::with_input) for a window that needs a different
    /// descriptor — a drop target, above all.
    fn with_input_desc(&mut self, description: &WindowDesc<'_>) -> (WindowId, VirtualInput) {
        let window = self.create_mapped(description);
        self.shell
            .set_mode(window, DisplayMode::Borderless { monitor: None })
            .expect("set_mode");
        self.pump_until("the fullscreen configure", |session| {
            session.size(window) == Some(OUTPUT_SIZE)
        });
        let input = VirtualInput::attach(&*self.shell, window).expect("virtual devices");
        // The seat gains its capabilities asynchronously; the backend only
        // creates its `wl_pointer` and `wl_keyboard` once it has seen them.
        self.pump_until("the seat to gain a keyboard", |session| {
            session
                .events
                .iter()
                .any(|event| matches!(event, ShellEvent::Focus { focused: true, .. }))
                || session
                    .shell
                    .window_state(window)
                    .is_ok_and(|state| state.focused)
        });
        self.take_names();
        (window, input)
    }

    /// Every `Key` event so far.
    fn keys(&self) -> Vec<(Option<KeyCode>, u32, Keysym, ButtonState, bool, Modifiers)> {
        self.events
            .iter()
            .filter_map(|event| match event {
                ShellEvent::Key {
                    key_code,
                    scancode,
                    keysym,
                    state,
                    repeat,
                    modifiers,
                    ..
                } => Some((*key_code, scancode.0, *keysym, *state, *repeat, *modifiers)),
                _ => None,
            })
            .collect()
    }

    fn text(&self) -> Vec<String> {
        self.events
            .iter()
            .filter_map(|event| match event {
                ShellEvent::TextCommit { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect()
    }

    /// Every pre-edit so far, with its cursor.
    fn preedits(&self) -> Vec<(String, Option<usize>)> {
        self.events
            .iter()
            .filter_map(|event| match event {
                ShellEvent::TextPreedit { text, cursor, .. } => Some((text.clone(), *cursor)),
                _ => None,
            })
            .collect()
    }

    /// Pumps for a fixed wall-clock period, which is the only way to observe
    /// something that must *not* happen.
    fn settle(&mut self, duration: Duration) {
        let until = Instant::now() + duration;
        while Instant::now() < until {
            self.pump();
            self.shell.wait_events(Some(Duration::from_millis(10)));
        }
    }
}

/// The headline of the slice: a real key press, through a real compositor,
/// arriving as the engine's own vocabulary.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn a_key_press_arrives_as_scancode_key_code_keysym_and_text() {
    let mut session = Session::open();
    let (window, input) = session.with_input("crcbl e2e keys");

    input.tap(evdev::KEY_A);
    session.pump_until("the key press and release", |session| {
        session
            .keys()
            .iter()
            .filter(|key| !key.4)
            .any(|key| key.3 == ButtonState::Released)
    });

    let keys = session.keys();
    let press = keys.first().copied().expect("a press arrived");
    assert_eq!(press.0, Some(KeyCode::KeyA), "the physical key");
    assert_eq!(
        press.1,
        evdev::KEY_A,
        "the scancode is the raw evdev code, so a key we have no name for is \
         still bindable"
    );
    assert_eq!(
        press.2,
        Keysym::from_char('a'),
        "the layout's symbol, from the keymap the compositor sent"
    );
    assert_eq!(press.3, ButtonState::Pressed);
    assert!(!press.4, "a fresh press is not a repeat");

    // Text is a separate event, and it follows its key rather than preceding it.
    assert_eq!(session.text(), vec!["a".to_string()]);
    let order: Vec<&'static str> = session
        .events
        .iter()
        .map(ShellEvent::name)
        .filter(|name| *name == "Key" || *name == "TextCommit")
        .collect();
    assert_eq!(order, ["Key", "TextCommit", "Key"], "press, text, release");

    // Every input event is attributed and timestamped.
    let key = session
        .events
        .iter()
        .find(|event| event.name() == "Key")
        .expect("Key");
    assert_eq!(key.window(), Some(window));
    assert!(key.is_input());
    let ShellEvent::Key { device, .. } = key else {
        panic!("wrong variant");
    };
    assert_ne!(
        *device,
        crcbl_shell::DeviceId::UNKNOWN,
        "a real seat has a real device id"
    );

    drop(input);
    session.shell.destroy_window(window).expect("destroy");
}

/// Escape and Return commit no text, because a text field wants them as keys.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn control_characters_are_keys_and_not_committed_text() {
    let mut session = Session::open();
    let (window, input) = session.with_input("crcbl e2e control");

    input.tap(evdev::KEY_ESC);
    session.pump_until("the escape key", |session| {
        session
            .keys()
            .iter()
            .any(|key| key.0 == Some(KeyCode::Escape))
    });
    session.settle(Duration::from_millis(150));

    assert!(
        session.text().is_empty(),
        "Escape produces \\u{{1b}} through XKB; a text field that received it \
         would insert a control character: {:?}",
        session.text()
    );
    drop(input);
    session.shell.destroy_window(window).expect("destroy");
}

/// Modifiers are stamped onto the event, and they change what the key means.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn modifiers_ride_on_each_event_and_shift_changes_the_keysym() {
    let mut session = Session::open();
    let (window, input) = session.with_input("crcbl e2e modifiers");

    input.key(evdev::KEY_LEFTSHIFT, true);
    input.tap(evdev::KEY_A);
    input.key(evdev::KEY_LEFTSHIFT, false);
    session.pump_until("the shifted A", |session| {
        session
            .keys()
            .iter()
            .any(|key| key.2 == Keysym::from_char('A'))
    });
    session.settle(Duration::from_millis(150));

    let shifted = session
        .keys()
        .into_iter()
        .find(|key| key.0 == Some(KeyCode::KeyA) && key.3 == ButtonState::Pressed)
        .expect("the A press");
    assert_eq!(shifted.2, Keysym::from_char('A'), "Shift+A is the capital");
    assert!(
        shifted.5.contains(Modifiers::SHIFT),
        "the modifier is on the event, not delivered separately: {:?}",
        shifted.5
    );
    assert_eq!(
        shifted.5.chord(),
        Modifiers::SHIFT,
        "nothing else is held: {:?}",
        shifted.5
    );
    // The modifier key's *own* event carries the state as it was when the key
    // was struck, so the Shift press itself reports no Shift. That is the X11
    // convention the seam adopted, and it is what a chord matcher wants: `Ctrl`
    // going down is not `Ctrl+Ctrl`.
    let shift_press = session
        .keys()
        .into_iter()
        .find(|key| key.0 == Some(KeyCode::ShiftLeft) && key.3 == ButtonState::Pressed)
        .expect("the Shift press");
    assert!(!shift_press.5.contains(Modifiers::SHIFT));
    assert_eq!(session.text(), vec!["A".to_string()]);

    // Shift itself is a key with a name, and it is left/right-distinguished.
    assert!(
        session
            .keys()
            .iter()
            .any(|key| key.0 == Some(KeyCode::ShiftLeft)),
        "the modifier key is reported too: {:?}",
        session.keys()
    );
    drop(input);
    session.shell.destroy_window(window).expect("destroy");
}

/// **Caps Lock changes `keysym` and leaves `shortcut_keysym` alone**, so
/// `Ctrl+a` with Caps Lock on still matches as `Ctrl+a`; Shift changes both.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn caps_lock_changes_the_keysym_and_not_the_shortcut_keysym() {
    let mut session = Session::open();
    let (window, input) = session.with_input("crcbl e2e caps lock");
    // `(keysym, shortcut_keysym, modifiers)` of every A press so far.
    let a_presses = |session: &Session| -> Vec<(Keysym, Keysym, Modifiers)> {
        session
            .events
            .iter()
            .filter_map(|event| match event {
                ShellEvent::Key {
                    key_code: Some(KeyCode::KeyA),
                    state: ButtonState::Pressed,
                    keysym,
                    shortcut_keysym,
                    modifiers,
                    ..
                } => Some((*keysym, *shortcut_keysym, *modifiers)),
                _ => None,
            })
            .collect()
    };

    input.tap(evdev::KEY_CAPSLOCK);
    input.tap(evdev::KEY_A);
    session.pump_until("the A with Caps Lock on", |session| {
        !a_presses(session).is_empty()
    });
    let (keysym, shortcut_keysym, modifiers) = a_presses(&session)[0];
    assert!(
        modifiers.contains(Modifiers::CAPS_LOCK),
        "Caps Lock is on: {modifiers:?}"
    );
    assert_eq!(
        keysym,
        Keysym::from_char('A'),
        "Caps Lock types the capital"
    );
    assert_eq!(
        shortcut_keysym,
        Keysym::from_char('a'),
        "a shortcut matches as if Caps Lock were off"
    );

    input.key(evdev::KEY_LEFTSHIFT, true);
    input.tap(evdev::KEY_A);
    input.key(evdev::KEY_LEFTSHIFT, false);
    input.tap(evdev::KEY_CAPSLOCK);
    input.key(evdev::KEY_LEFTSHIFT, true);
    input.tap(evdev::KEY_A);
    input.key(evdev::KEY_LEFTSHIFT, false);
    session.pump_until("the two shifted As", |session| {
        a_presses(session).len() == 3
    });
    let presses = a_presses(&session);
    assert_eq!(
        presses[1].1,
        Keysym::from_char('A'),
        "Shift is a shortcut's own modifier, Caps Lock on or not: {presses:?}"
    );
    assert!(!presses[2].2.contains(Modifiers::CAPS_LOCK), "{presses:?}");
    assert_eq!(
        (presses[2].0, presses[2].1),
        (Keysym::from_char('A'), Keysym::from_char('A')),
        "Shift with Caps Lock off: {presses:?}"
    );
    drop(input);
    session.shell.destroy_window(window).expect("destroy");
}

/// **An input method composes only for a window that asks for one**, and
/// what it composes arrives as the seam's pre-edit and commit: the pre-edit
/// while it is in progress, then the commit with the pre-edit cleared.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn an_input_method_composes_for_a_window_that_asks_and_only_then() {
    let mut session = Session::open();
    let (window, input) = session.with_input("crcbl e2e text input");
    let method = InputMethod::attach(&*session.shell, window).expect("an input method");

    session.settle(Duration::from_millis(200));
    assert!(
        !method.is_active(),
        "a window that has not asked has no input method"
    );

    session
        .shell
        .set_text_input(window, Some(TextPurpose::Normal))
        .expect("enable text input");
    session.pump_until("the input method to activate", |_| method.is_active());

    method.preedit(c"ka", 2);
    session.pump_until("the pre-edit", |session| !session.preedits().is_empty());
    assert_eq!(session.preedits(), vec![("ka".to_string(), Some(2))]);

    method.commit(c"か");
    session.pump_until("the commit", |session| !session.text().is_empty());
    session.pump_until("the pre-edit to clear", |session| {
        session.preedits().len() == 2
    });
    assert_eq!(session.text(), vec!["か".to_string()]);
    assert_eq!(
        session.preedits(),
        vec![("ka".to_string(), Some(2)), (String::new(), None)],
        "a commit sent without a pre-edit ends the pre-edit"
    );

    session
        .shell
        .set_text_input(window, None)
        .expect("disable text input");
    session.pump_until("the input method to deactivate", |_| !method.is_active());

    drop(method);
    drop(input);
    session.shell.destroy_window(window).expect("destroy");
}

/// A password field reaches the input method as one: `text-input-v3`'s
/// `password` purpose with the `hidden_text` and `sensitive_data` hints, the
/// values the protocol XML gives them, and an ordinary field as `normal` with
/// none.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn a_password_field_tells_the_input_method_to_keep_nothing() {
    const HIDDEN_TEXT: u32 = 0x40;
    const SENSITIVE_DATA: u32 = 0x80;
    const PURPOSE_NORMAL: u32 = 0;
    const PURPOSE_PASSWORD: u32 = 8;
    let mut session = Session::open();
    let (window, input) = session.with_input("crcbl e2e password");
    let method = InputMethod::attach(&*session.shell, window).expect("an input method");

    session
        .shell
        .set_text_input(window, Some(TextPurpose::Normal))
        .expect("an ordinary field");
    session.pump_until("the input method to activate", |_| method.is_active());
    assert_eq!(method.content_type(), (0, PURPOSE_NORMAL));

    session
        .shell
        .set_text_input(window, Some(TextPurpose::Password))
        .expect("a password field");
    session.pump_until("the password's content type", |_| {
        method.content_type().1 == PURPOSE_PASSWORD
    });
    assert_eq!(
        method.content_type(),
        (HIDDEN_TEXT | SENSITIVE_DATA, PURPOSE_PASSWORD)
    );
    assert!(method.is_active(), "still composing, as a password field");

    drop(method);
    drop(input);
    session.shell.destroy_window(window).expect("destroy");
}

/// A dead key commits nothing and composes with the key after it, by the
/// table `run-wayland-e2e.sh` names in `XCOMPOSEFILE`; a key with no sequence
/// after the dead key cancels it and commits nothing.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn a_dead_key_composes_with_the_key_after_it() {
    let mut session = Session::open();
    let (window, input) = session.with_input("crcbl e2e compose");

    for key in [
        evdev::KEY_APOSTROPHE,
        evdev::KEY_E,
        evdev::KEY_APOSTROPHE,
        evdev::KEY_A,
        evdev::KEY_A,
    ] {
        input.tap(key);
    }
    session.pump_until("every key's release", |session| {
        session
            .keys()
            .iter()
            .filter(|key| key.3 == ButtonState::Released)
            .count()
            == 5
    });
    assert_eq!(
        session.text(),
        vec!["é".to_string(), "a".to_string()],
        "the dead key and `e` compose, and `a` after a dead key cancels it"
    );

    drop(input);
    session.shell.destroy_window(window).expect("destroy");
}

/// The shell synthesizes repeats from `repeat_info`, and flags every one.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn a_held_key_repeats_and_the_repeats_are_flagged() {
    let mut session = Session::open();
    let (window, input) = session.with_input("crcbl e2e repeat");

    input.key(evdev::KEY_A, true);
    session.pump_until("the first synthesized repeat", |session| {
        session.keys().iter().any(|key| key.4)
    });
    // Long enough for several at any plausible rate.
    session.settle(Duration::from_millis(400));
    input.key(evdev::KEY_A, false);
    session.settle(Duration::from_millis(300));

    let keys = session.keys();
    let repeats: Vec<_> = keys.iter().filter(|key| key.4).collect();
    assert!(
        repeats.len() >= 2,
        "a held key repeats more than once: {keys:?}"
    );
    for repeat in &repeats {
        assert_eq!(repeat.0, Some(KeyCode::KeyA));
        assert_eq!(
            repeat.3,
            ButtonState::Pressed,
            "a repeat is a press; it never produces a release edge, which is \
             what keeps hold-pattern detection correct"
        );
    }
    // Exactly one real press and one real release, whatever happened in
    // between: the repeats must not have invented edges.
    let real: Vec<_> = keys.iter().filter(|key| !key.4).collect();
    assert_eq!(real.len(), 2, "one press, one release: {real:?}");
    assert_eq!(real[0].3, ButtonState::Pressed);
    assert_eq!(real[1].3, ButtonState::Released);

    // The key timestamps rise monotonically and are spaced by the compositor's
    // rate, not quantized to whenever `pump` happened to run.
    //
    // Collected *before* the clear below, which is the repeat sequence this is
    // about. Reading them after it — as this did — left the list empty and the
    // `windows(2)` check vacuously true, which reads as coverage and is not.
    //
    // Over `Key` events specifically, and that is not a narrowing: it is the
    // claim the comment above has always made. Mixing kinds does not test it,
    // because `wl_keyboard.key` carries a **millisecond** and `wl_pointer.enter`
    // carries no timestamp at all, so the backend stamps the latter from its own
    // clock at full precision. Two events in the same millisecond then order
    // either way — a truncation artefact of the protocol rather than anything
    // the backend chose, and an assertion that failed on it would be reporting
    // Wayland's units as a defect.
    let times: Vec<Duration> = session
        .events
        .iter()
        .filter(|event| matches!(event, ShellEvent::Key { .. }))
        .filter_map(|event| event.time().map(crcbl_shell::EventTime::as_duration))
        .collect();
    assert!(
        times.len() > repeats.len(),
        "every repeat carried a timestamp, and so did the press and release \
         around them: {times:?}"
    );
    assert!(
        times.windows(2).all(|pair| pair[1] >= pair[0]),
        "timestamps never go backwards: {times:?}"
    );

    // Each repeat types as its press did, and after it.
    assert_eq!(
        session.text(),
        vec!["a".to_string(); repeats.len() + 1],
        "the press and every repeat commit the key's text"
    );
    let order: Vec<&'static str> = session
        .events
        .iter()
        .map(ShellEvent::name)
        .filter(|name| *name == "Key" || *name == "TextCommit")
        .collect();
    assert!(
        order
            .windows(2)
            .all(|pair| pair != ["TextCommit", "TextCommit"]),
        "text follows its key, one commit per press: {order:?}"
    );

    // And repeats stop on release rather than running forever.
    session.events.clear();
    session.settle(Duration::from_millis(300));
    assert!(
        session.keys().is_empty(),
        "the release stopped the repeat: {:?}",
        session.keys()
    );

    drop(input);
    session.shell.destroy_window(window).expect("destroy");
}

/// **Dropping the devices waits for the compositor to read what they sent.** A
/// compositor that sees a client hang up discards what it has not read, a
/// key's release included, so a test that only flushed could leave that key
/// held for the next one. Asked without a pump, which would read the answer
/// itself and could be in time for it either way.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn input_sent_before_the_devices_are_dropped_has_been_answered() {
    let mut session = Session::open();
    let (window, input) = session.with_input("crcbl e2e drop");
    // Keys reach this window before the one that is counted.
    input.tap(evdev::KEY_A);
    session.pump_until("the first release", |session| {
        session
            .keys()
            .iter()
            .any(|key| key.3 == ButtonState::Released)
    });
    let before = key_releases_dispatched();

    input.tap(evdev::KEY_A);
    drop(input);

    assert_eq!(
        key_releases_dispatched() - before,
        1,
        "the release had not come back when the drop returned"
    );
    session.shell.destroy_window(window).expect("destroy");
}

/// Pointer focus, motion, buttons — from a compositor that hit-tested them.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn pointer_focus_motion_and_buttons_come_back_in_window_pixels() {
    let mut session = Session::open();
    let (window, input) = session.with_input("crcbl e2e pointer");

    input.move_to(960, 540, LAYOUT_SIZE);
    session.pump_until("the pointer to enter the surface", |session| {
        session.names().contains(&"PointerFocus")
    });
    let entered = session
        .events
        .iter()
        .find_map(|event| match event {
            ShellEvent::PointerFocus {
                entered: true,
                position,
                ..
            } => Some(*position),
            _ => None,
        })
        .expect("an enter with a position");
    let entered = entered.expect("the compositor said where");
    assert!(
        (entered.x - 960.0).abs() < 2.0 && (entered.y - 540.0).abs() < 2.0,
        "the pointer entered where it was put, in window pixels: {entered:?}"
    );

    session.take_names();
    input.move_to(200, 300, LAYOUT_SIZE);
    // Wait for the motion that carries the *new* position, not merely for any
    // motion: the enter above can still have one in flight, and a probe that
    // accepted it would pass on a stale value.
    session.pump_until("a motion event at the new position", |session| {
        session.events.iter().any(|event| match event {
            ShellEvent::PointerMotion { abs: Some(abs), .. } => {
                (abs.x - 200.0).abs() < 2.0 && (abs.y - 300.0).abs() < 2.0
            }
            _ => false,
        })
    });

    session.take_names();
    input.button(evdev::BTN_LEFT, true);
    input.button(evdev::BTN_LEFT, false);
    input.button(evdev::BTN_SIDE, true);
    input.button(evdev::BTN_SIDE, false);
    session.pump_until("four button events", |session| {
        session
            .events
            .iter()
            .filter(|event| event.name() == "Button")
            .count()
            >= 4
    });
    let buttons: Vec<(PointerButton, ButtonState)> = session
        .events
        .iter()
        .filter_map(|event| match event {
            ShellEvent::Button { button, state, .. } => Some((*button, *state)),
            _ => None,
        })
        .collect();
    assert_eq!(
        buttons,
        [
            (PointerButton::Left, ButtonState::Pressed),
            (PointerButton::Left, ButtonState::Released),
            (PointerButton::Back, ButtonState::Pressed),
            (PointerButton::Back, ButtonState::Released),
        ],
        "BTN_SIDE is the thumb 'back' button, not an anonymous index"
    );
    let position = session
        .events
        .iter()
        .find_map(|event| match event {
            ShellEvent::Button { position, .. } => Some(*position),
            _ => None,
        })
        .expect("Button");
    assert!(
        position.is_some(),
        "a click carries where it happened; that is the whole event"
    );

    drop(input);
    session.shell.destroy_window(window).expect("destroy");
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

/// The pointer outside an input region is not the window's: moving there
/// leaves the window as moving onto any other surface would, and `None` gives
/// the whole window back.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn the_pointer_outside_an_input_region_leaves_the_window() {
    let mut session = Session::open();
    assert!(
        session.shell.caps().contains(ShellCaps::INPUT_REGION),
        "wl_surface.set_input_region is core protocol"
    );
    let (window, input) = session.with_input("crcbl e2e input region");
    // The right half of the fullscreen window.
    let half = OUTPUT_SIZE.width / 2;
    let middle = OUTPUT_SIZE.height / 2;
    let region = [PhysicalRect::new(
        i32::try_from(half).expect("an output is narrower than i32::MAX"),
        0,
        OUTPUT_SIZE.width - half,
        OUTPUT_SIZE.height,
    )];
    session
        .shell
        .set_input_region(window, Some(&region))
        .expect("set_input_region");
    crcbl_shell::wayland_test_support::roundtrip(&*session.shell, window).expect("roundtrip");

    let at = |position: Option<crcbl_shell::PhysicalPoint>, x: u32| {
        position.is_some_and(|position| (position.x - f64::from(x)).abs() < 2.0)
    };
    let inside = half + half / 2;
    input.move_to(inside, middle, LAYOUT_SIZE);
    session.pump_until("the pointer over the region", |session| {
        session.events.iter().any(|event| match event {
            ShellEvent::PointerFocus {
                window: w,
                entered: true,
                position,
                ..
            } => *w == window && at(*position, inside),
            ShellEvent::PointerMotion { window: w, abs, .. } => *w == window && at(*abs, inside),
            _ => false,
        })
    });

    session.take_names();
    input.move_to(half / 2, middle, LAYOUT_SIZE);
    session.pump_until("the pointer to leave outside the region", |session| {
        session.events.iter().any(|event| {
            matches!(event, ShellEvent::PointerFocus { window: w, entered: false, .. } if *w == window)
        })
    });

    session.take_names();
    session
        .shell
        .set_input_region(window, None)
        .expect("the whole window back");
    crcbl_shell::wayland_test_support::roundtrip(&*session.shell, window).expect("roundtrip");
    let outside = half / 4;
    input.move_to(outside, middle, LAYOUT_SIZE);
    session.pump_until("the pointer to enter where the region was not", |session| {
        session.events.iter().any(|event| match event {
            ShellEvent::PointerFocus {
                window: w,
                entered: true,
                position,
                ..
            } => *w == window && at(*position, outside),
            _ => false,
        })
    });

    drop(input);
    session.shell.destroy_window(window).expect("destroy");
}

/// **Crossing from one of our windows into another leaves the first before
/// entering the second.** The Wayland half of the Win32 fix in which the
/// second window's arrival swallowed the first's leave, so the first stayed
/// hovered: here `wl_pointer.leave` and `enter` name their surfaces, and each
/// must reach its own window, in that order.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn crossing_into_another_of_our_windows_leaves_the_first() {
    let mut session = Session::open();
    let first = session.create_mapped(&tiled("crcbl e2e left tile"));
    let second = session.create_mapped(&tiled("crcbl e2e right tile"));
    let half = PhysicalSize::new(OUTPUT_SIZE.width / 2, OUTPUT_SIZE.height);
    session.pump_until("two tiles side by side", |session| {
        session.size(first) == Some(half) && session.size(second) == Some(half)
    });
    let input = VirtualInput::attach(&*session.shell, first).expect("virtual devices");
    let middle = OUTPUT_SIZE.height / 2;
    let focus = |events: &[ShellEvent], of: WindowId, entered: bool| {
        events.iter().position(|event| {
            matches!(event, ShellEvent::PointerFocus { window, entered: e, .. }
                if *window == of && *e == entered)
        })
    };

    // sway puts the first tile on the left.
    input.move_to(half.width / 2, middle, LAYOUT_SIZE);
    session.pump_until("the pointer in the left tile", |session| {
        focus(&session.events, first, true).is_some()
    });
    session.events.clear();

    input.move_to(half.width + half.width / 2, middle, LAYOUT_SIZE);
    session.pump_until("the pointer in the right tile", |session| {
        focus(&session.events, second, true).is_some()
    });
    let left = focus(&session.events, first, false);
    let entered = focus(&session.events, second, true);
    assert!(
        left.is_some_and(|left| entered.is_some_and(|entered| left < entered)),
        "the left tile hears its leave before the right one its entry: {:?}",
        session.names()
    );

    drop(input);
    session.shell.destroy_window(second).expect("destroy");
    session.shell.destroy_window(first).expect("destroy");
}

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

/// A wheel detent is detents, not the pixel count the compositor made up.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn a_wheel_notch_is_reported_as_a_detent_not_as_pixels() {
    let mut session = Session::open();
    let (window, input) = session.with_input("crcbl e2e wheel");

    input.move_to(960, 540, LAYOUT_SIZE);
    session.pump_until("the pointer to enter", |session| {
        session.names().contains(&"PointerFocus")
    });
    session.take_names();

    input.wheel(1);
    session.pump_until("a wheel event", |session| {
        session.names().contains(&"Wheel")
    });
    // Everything else the compositor had queued has been delivered by now, so
    // the "exactly one Wheel" count below is counting this notch alone.
    session.settle(Duration::from_millis(150));
    let delta = session
        .events
        .iter()
        .find_map(|event| match event {
            ShellEvent::Wheel { delta, .. } => Some(*delta),
            _ => None,
        })
        .expect("Wheel");
    match delta {
        ScrollDelta::Lines { x, y } => {
            assert!((x).abs() < f32::EPSILON, "a vertical notch has no x: {x}");
            assert!(
                (y.abs() - 1.0).abs() < 0.01,
                "one notch is one detent, not {y}"
            );
        }
        ScrollDelta::Pixels { .. } => panic!(
            "a notched wheel reported pixels; `ScrollDelta` exists precisely so \
             this cannot be collapsed: {delta:?}"
        ),
    }
    // Exactly one wheel event for one notch, even though the compositor sends
    // an `axis` and an `axis_value120` for it.
    assert_eq!(
        session
            .events
            .iter()
            .filter(|event| event.name() == "Wheel")
            .count(),
        1,
        "one notch is one event: {:?}",
        session.names()
    );

    drop(input);
    session.shell.destroy_window(window).expect("destroy");
}

/// The other half of [`ScrollDelta`]: a touchpad reports pixels.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn a_touchpad_scroll_is_reported_as_pixels_not_as_detents() {
    let mut session = Session::open();
    let (window, input) = session.with_input("crcbl e2e touchpad");

    input.move_to(960, 540, LAYOUT_SIZE);
    session.pump_until("the pointer to enter", |session| {
        session.names().contains(&"PointerFocus")
    });
    session.take_names();

    input.touchpad_scroll(13.0);
    session.pump_until("a wheel event", |session| {
        session.names().contains(&"Wheel")
    });
    let delta = session
        .events
        .iter()
        .find_map(|event| match event {
            ShellEvent::Wheel { delta, .. } => Some(*delta),
            _ => None,
        })
        .expect("Wheel");
    match delta {
        ScrollDelta::Pixels { x, y } => {
            assert!(x.abs() < 1e-6, "a vertical scroll has no x: {x}");
            assert!(
                (y + 13.0).abs() < 0.5,
                "13 px down is -13 in the engine's away-from-the-user \
                 convention, got {y}"
            );
        }
        ScrollDelta::Lines { .. } => panic!(
            "a continuous scroll was rounded into detents; a touchpad has no \
             detents to round to: {delta:?}"
        ),
    }

    drop(input);
    session.shell.destroy_window(window).expect("destroy");
}

/// Pointer lock plus relative motion — the pair a first-person camera needs.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn a_locked_pointer_reports_raw_motion_and_no_absolute_position() {
    let mut session = Session::open();
    let (window, input) = session.with_input("crcbl e2e lock");

    input.move_to(960, 540, LAYOUT_SIZE);
    session.pump_until("the pointer to enter", |session| {
        session.names().contains(&"PointerFocus")
    });

    session
        .shell
        .set_pointer_mode(window, PointerMode::Locked)
        .expect("pointer-constraints is advertised");
    assert_eq!(
        session
            .shell
            .window_state(window)
            .expect("live")
            .pointer_mode,
        PointerMode::Locked
    );
    session.settle(Duration::from_millis(200));
    session.take_names();

    input.move_by(12.0, -7.0);
    // Again, the *specific* delta rather than any relative motion: an absolute
    // move still in flight from before the lock also carries one.
    session.pump_until("the relative motion we sent", |session| {
        session.events.iter().any(|event| match event {
            ShellEvent::PointerMotion {
                raw_delta: Some((dx, dy)),
                ..
            } => (dx - 12.0).abs() < 1.0 && (dy + 7.0).abs() < 1.0,
            _ => false,
        })
    });
    for event in &session.events {
        if let ShellEvent::PointerMotion { abs, .. } = event {
            assert_eq!(
                *abs, None,
                "a locked pointer has no meaningful absolute position, and \
                 reporting the frozen one would make a camera appear to work"
            );
        }
    }

    // Unlocking restores absolute reporting.
    session
        .shell
        .set_pointer_mode(window, PointerMode::Free)
        .expect("free");
    session.settle(Duration::from_millis(200));
    session.take_names();
    input.move_to(400, 400, LAYOUT_SIZE);
    session.pump_until("absolute motion again", |session| {
        session
            .events
            .iter()
            .any(|event| matches!(event, ShellEvent::PointerMotion { abs: Some(_), .. }))
    });

    drop(input);
    session.shell.destroy_window(window).expect("destroy");
}

/// Confinement is a separate capability and a separate constraint object.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn confining_the_pointer_is_accepted_and_reported_in_window_state() {
    let mut session = Session::open();
    let (window, input) = session.with_input("crcbl e2e confine");

    session
        .shell
        .set_pointer_mode(window, PointerMode::Confined)
        .expect("pointer-constraints advertises confine too");
    assert_eq!(
        session
            .shell
            .window_state(window)
            .expect("live")
            .pointer_mode,
        PointerMode::Confined
    );
    // Switching straight from one constraint to the other must destroy the
    // first: `zwp_pointer_constraints_v1` raises `already_constrained` and
    // disconnects the client otherwise, which would show up as every later
    // assertion failing at once.
    session
        .shell
        .set_pointer_mode(window, PointerMode::Locked)
        .expect("relock");
    session
        .shell
        .set_pointer_mode(window, PointerMode::Free)
        .expect("free");
    session.settle(Duration::from_millis(200));
    assert!(
        session.shell.window_state(window).is_ok(),
        "the connection survived three constraint changes"
    );

    drop(input);
    session.shell.destroy_window(window).expect("destroy");
}

/// Hiding the cursor needs no buffer, and a shape goes through
/// `cursor-shape-v1`, which sway offers.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn hiding_the_cursor_and_naming_every_shape_are_valid_protocol() {
    let mut session = Session::open();
    let (window, input) = session.with_input("crcbl e2e cursor");
    input.move_to(960, 540, LAYOUT_SIZE);
    session.pump_until("the pointer to enter", |session| {
        session.names().contains(&"PointerFocus")
    });

    // A shape the compositor's bound version lacks is `invalid_shape`, a
    // protocol error that disconnects the client, so every shape is sent.
    assert!(session.shell.caps().contains(ShellCaps::CURSOR_SHAPE));
    session.shell.set_cursor(window, None).expect("hide");
    for &shape in CursorIcon::ALL {
        session
            .shell
            .set_cursor(window, Some(shape))
            .expect("a shape is applied");
    }
    // A protocol error closes the connection, after which nothing arrives:
    // motion reaching the window is the proof none was raised.
    session.take_names();
    input.move_to(980, 560, LAYOUT_SIZE);
    session.pump_until(
        "motion after a null-surface set_cursor and every set_shape",
        |session| session.names().contains(&"PointerMotion"),
    );

    drop(input);
    session.shell.destroy_window(window).expect("destroy");
}

/// Unplugging the seat's devices mid-session is survivable.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn a_seat_that_loses_its_devices_drops_focus_and_keeps_running() {
    let mut session = Session::open();
    let (window, input) = session.with_input("crcbl e2e hotplug");
    input.move_to(960, 540, LAYOUT_SIZE);
    session.pump_until("the pointer to enter", |session| {
        session.names().contains(&"PointerFocus")
    });
    session.take_names();

    // Unplug both. `wl_seat.capabilities` drops to zero, and the backend has to
    // release its `wl_pointer` and `wl_keyboard` without leaving the window
    // focused by a device that no longer exists.
    drop(input);
    session.pump_until("the pointer to leave with its device", |session| {
        session
            .events
            .iter()
            .any(|event| matches!(event, ShellEvent::PointerFocus { entered: false, .. }))
    });
    session.settle(Duration::from_millis(200));
    assert!(
        session.shell.window_state(window).is_ok(),
        "losing every input device is not a disconnect"
    );

    // And plugging them back in works, which is the half that a shell that
    // only handled removal would fail.
    let input = VirtualInput::attach(&*session.shell, window).expect("replug");
    session.take_names();
    input.move_to(500, 500, LAYOUT_SIZE);
    session.pump_until("the pointer to come back", |session| {
        session.names().contains(&"PointerFocus")
    });

    drop(input);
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

/// Restores the output's scale when a fractional-scale test is done, however it
/// ends.
struct OutputScale;

impl Drop for OutputScale {
    fn drop(&mut self) {
        wm_output_scale(OUTPUT_NAME, "1");
        wait_for_output(OUTPUT_NAME, |monitor| {
            (monitor.scale_factor - 1.0).abs() < 1e-9 && monitor.size() == OUTPUT_SIZE
        });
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

/// The epoch contract, exercised through the seam rather than asserted about.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn aligning_the_event_clock_moves_input_timestamps_onto_the_engine_epoch() {
    let mut session = Session::open();
    let (window, input) = session.with_input("crcbl e2e clock");

    // Pretend the engine clock has been running for a minute before the shell
    // was created. Every subsequent timestamp must be past that mark.
    session.shell.align_event_clock(Duration::from_secs(60));
    session.take_names();

    input.tap(evdev::KEY_A);
    session.pump_until("a timestamped input event", |session| {
        session.events.iter().any(ShellEvent::is_input)
    });
    let time = session
        .events
        .iter()
        .find_map(ShellEvent::time)
        .expect("an input event")
        .as_duration();
    assert!(
        time >= Duration::from_secs(60),
        "after alignment the compositor's clock reads as engine time, got {time:?}"
    );
    assert!(
        time < Duration::from_secs(600),
        "and it is not the raw CLOCK_MONOTONIC value, which is uptime: {time:?}"
    );

    drop(input);
    session.shell.destroy_window(window).expect("destroy");
}

// ---------------------------------------------------------------------------
// P0.5c — clipboard and drag-and-drop, with a real second client
// ---------------------------------------------------------------------------

/// The `app_id` of the *peer* client, so `swaymsg` can tell the two apart when
/// a test has to move keyboard focus between them.
const PEER_APP_ID: &str = "sh.kryptic.crcbl.e2e.peer";

/// A window belonging to the peer client.
fn peer_desc(title: &str) -> WindowDesc<'_> {
    WindowDesc {
        title,
        app_id: PEER_APP_ID,
        size: LogicalSize::new(480.0, 320.0),
        ..WindowDesc::default()
    }
}

/// Moves keyboard focus to the named application, and fails if sway will not.
///
/// Focus is load-bearing rather than cosmetic here: `wl_data_device.selection`
/// is delivered **only** to the client with keyboard focus on that seat, so a
/// clipboard test that does not control focus is testing nothing.
fn focus_app(app_id: &str) {
    // Anchored, and with the dots escaped: sway matches criteria as **regular
    // expressions**, unanchored, so a bare `sh.kryptic.crcbl.e2e` also matches
    // `sh.kryptic.crcbl.e2e.peer` — and focusing "either of the two windows"
    // is not a test, it is a coin flip.
    assert!(
        wm_focus(app_id),
        "swaymsg could not focus {app_id}; the clipboard tests need it and must \
         not quietly pass without it"
    );
}

impl Session {
    /// The answer to one [`Shell::clipboard_request`], if it has arrived.
    fn clipboard_answer(
        &self,
        request: crcbl_shell::ClipboardRequestId,
    ) -> Option<(crcbl_shell::ReceivedMime, crcbl_shell::ClipboardContent)> {
        self.events.iter().find_map(|event| match event {
            ShellEvent::ClipboardData {
                request: which,
                mime,
                content,
                ..
            } if *which == request => Some((mime.clone(), content.clone())),
            _ => None,
        })
    }

    /// Every file dropped so far.
    fn drops(&self) -> Vec<(std::path::PathBuf, Option<crcbl_shell::PhysicalPoint>)> {
        self.events
            .iter()
            .filter_map(|event| match event {
                ShellEvent::DroppedFile { path, position, .. } => Some((path.clone(), *position)),
                _ => None,
            })
            .collect()
    }

    /// A focused, mapped window with a keyboard on its seat, and **not**
    /// fullscreen.
    ///
    /// The clipboard needs focus (that is where `wl_data_device.selection` is
    /// delivered) and a serial (that is what `set_selection` quotes), and
    /// neither needs the pointer. Fullscreen is worse than unnecessary here: a
    /// fullscreen window on sway keeps focus when a second client maps a
    /// window, so a peer would never receive the selection at all.
    fn with_keyboard(&mut self, title: &str) -> (WindowId, VirtualInput) {
        let window = self.create_mapped(&desc(title, LogicalSize::new(640.0, 360.0)));
        let input = VirtualInput::attach(&*self.shell, window).expect("virtual devices");
        // Waited for by *typing*, not by reading `WindowState::focused`. The
        // flag is already true from `xdg_toplevel.state.activated`, which a
        // compositor sets before the seat even has a keyboard — and what a
        // clipboard write needs is not focus, it is a **serial**, which only a
        // real input event carries. A key that comes back is proof of both.
        let deadline = Instant::now() + WAIT;
        loop {
            input.tap(evdev::KEY_A);
            self.pump();
            if self
                .events
                .iter()
                .any(|event| matches!(event, ShellEvent::Key { .. }))
            {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for a key to reach {title}, so the seat has \
                 no serial to claim the selection with"
            );
            self.shell.wait_events(Some(Duration::from_millis(20)));
        }
        self.take_names();
        (window, input)
    }

    /// A focused, mapped, fullscreen window with input devices, which either
    /// does or does not accept drops.
    fn dropping_window(&mut self, title: &str, accept_drops: bool) -> (WindowId, VirtualInput) {
        self.with_input_desc(&WindowDesc {
            accept_drops,
            ..desc(title, LogicalSize::new(640.0, 360.0))
        })
    }

    /// A mapped window on this connection that the compositor has focused.
    fn mapped_peer_window(&mut self, title: &str) -> WindowId {
        let window = self.create_mapped(&peer_desc(title));
        // Explicitly, rather than trusting sway's new-window focus policy,
        // which depends on what else is on the workspace.
        focus_app(PEER_APP_ID);
        self.pump_until("the peer window to be focused", |session| {
            session
                .shell
                .window_state(window)
                .is_ok_and(|state| state.focused)
        });
        window
    }
}

/// Pumps two clients until `ready`, or fails naming what never happened.
///
/// Both have to be pumped: a clipboard transfer is one client writing while the
/// other reads, and a test that only drove the reader would deadlock against
/// its own peer — which is exactly the failure a blocking implementation has
/// against a real one.
fn pump_pair(
    ours: &mut Session,
    peer: &mut Session,
    what: &str,
    ready: impl Fn(&Session, &Session) -> bool,
) {
    let deadline = Instant::now() + WAIT;
    loop {
        ours.pump();
        peer.pump();
        if ready(ours, peer) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "timed out after {WAIT:?} waiting for {what}; ours: {:?}, peer: {:?}",
            ours.names(),
            peer.names()
        );
        ours.shell.wait_events(Some(Duration::from_millis(10)));
        peer.shell.wait_events(Some(Duration::from_millis(10)));
    }
}

/// Pastes once, and returns the bytes.
///
/// **There is no retry loop here, and that is the assertion.** Before P0.5c's
/// seam revision there had to be one: `wl_data_device.selection` is
/// asynchronous and focus-gated, so a request issued a moment early was
/// answered "there is nothing to paste", and only asking again got the bytes —
/// a loop no editor's paste command would ever contain. The backend now holds
/// the request until it can answer it, so one request is enough, and anything
/// other than [`ClipboardContent::Bytes`] here is a regression rather than a
/// reason to ask again.
fn paste_bytes(
    ours: &mut Session,
    mut peer: Option<&mut Session>,
    window: WindowId,
    mime: crcbl_shell::MimeType,
    what: &str,
) -> (crcbl_shell::ReceivedMime, Vec<u8>) {
    let request = ours
        .shell
        .clipboard_request(window, mime)
        .expect("clipboard capability");
    let deadline = Instant::now() + WAIT;
    loop {
        ours.pump();
        if let Some(peer) = peer.as_deref_mut() {
            peer.pump();
        }
        if let Some((spelling, content)) = ours.clipboard_answer(request) {
            let crcbl_shell::ClipboardContent::Bytes(bytes) = content else {
                panic!(
                    "{what} was answered {} on the first and only request; \
                     the seam is back to making consumers retry",
                    content.name()
                );
            };
            return (spelling, bytes);
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {what}; events: {:?}",
            ours.names()
        );
        ours.shell.wait_events(Some(Duration::from_millis(10)));
        if let Some(peer) = peer.as_deref_mut() {
            peer.shell.wait_events(Some(Duration::from_millis(10)));
        }
    }
}

/// We publish a selection and a genuinely separate Wayland client reads it.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn a_selection_we_publish_is_read_by_another_client() {
    let mut session = Session::open();
    let (window, input) = session.with_keyboard("crcbl e2e copy");

    // `set_selection` quotes an input serial, so a window that has never been
    // touched cannot claim the clipboard. This one has keyboard focus, which is
    // where its serial comes from.
    session
        .shell
        .clipboard_offer(
            window,
            &[
                crcbl_shell::ClipboardOffer::text("engine text"),
                crcbl_shell::ClipboardOffer::ron("(node:1)"),
            ],
        )
        .expect("claiming the selection");
    session.pump();

    // A second connection is a second client as far as the compositor is
    // concerned: its own `wl_data_device`, its own offers, its own everything.
    let mut peer = Session::open();
    let peer_window = peer.mapped_peer_window("crcbl e2e paste");

    // The peer only receives `wl_data_device.selection` once it has focus,
    // which mapping its window gave it.
    let (mime, data) = paste_bytes(
        &mut peer,
        Some(&mut session),
        peer_window,
        crcbl_shell::MimeType::CrcblRon,
        "the peer's paste",
    );
    assert_eq!(
        data, b"(node:1)",
        "the lossless engine format crossed the compositor intact"
    );
    assert_eq!(mime.as_str(), "application/x-crcbl+ron");

    // The other half of "offer both": a peer that wants text gets text, from
    // the same selection, without a second copy.
    let (_, text) = paste_bytes(
        &mut peer,
        Some(&mut session),
        peer_window,
        crcbl_shell::MimeType::TextUtf8,
        "the peer's text paste",
    );
    assert_eq!(text, b"engine text");

    drop(input);
    peer.shell.destroy_window(peer_window).expect("destroy");
    session.shell.destroy_window(window).expect("destroy");
}

/// Another client publishes, we read — including a format this engine cannot
/// name and a spelling it would never produce.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn a_peers_selection_arrives_spelled_the_way_the_peer_spelled_it() {
    let mut session = Session::open();
    let (window, input) = session.with_keyboard("crcbl e2e paste");

    let mut peer = Session::open();
    let peer_window = peer.mapped_peer_window("crcbl e2e copy");
    // Bare `text/plain` — the spelling GTK and every X11 client use, and one
    // `MimeType::TextUtf8` never produces — plus a vendor format the engine has
    // no variant for at all. This is what `ReceivedMime` exists for.
    peer.shell
        .clipboard_offer(
            peer_window,
            &[
                crcbl_shell::ClipboardOffer {
                    mime: crcbl_shell::MimeType::Other("text/plain"),
                    bytes: b"from another application",
                },
                crcbl_shell::ClipboardOffer {
                    mime: crcbl_shell::MimeType::Other("application/vnd.some-editor.scene+json"),
                    bytes: b"{\"scene\":1}",
                },
            ],
        )
        .expect("the peer claims the selection");
    peer.pump();

    // The selection reaches us only when we have focus again.
    focus_app(APP_ID);
    pump_pair(&mut session, &mut peer, "focus to come back", |ours, _| {
        ours.shell
            .window_state(window)
            .is_ok_and(|state| state.focused)
    });

    let (mime, data) = paste_bytes(
        &mut session,
        Some(&mut peer),
        window,
        crcbl_shell::MimeType::TextUtf8,
        "our paste",
    );
    assert_eq!(data, b"from another application");
    assert_eq!(
        mime.as_str(),
        "text/plain",
        "the peer's spelling survives; canonicalizing it would make an X11 \
         backend answer a target atom nobody asked for"
    );
    assert!(
        mime.matches(crcbl_shell::MimeType::TextUtf8),
        "and a paste handler asking for utf-8 text still recognises it"
    );
    assert_ne!(
        mime,
        crcbl_shell::ReceivedMime::from(crcbl_shell::MimeType::TextUtf8),
        "which is not the same thing as being equal to our own spelling"
    );

    // A format the engine cannot name in its own source is still readable, and
    // still reported with the string the peer chose.
    let (mime, data) = paste_bytes(
        &mut session,
        Some(&mut peer),
        window,
        crcbl_shell::MimeType::Other("application/vnd.some-editor.scene+json"),
        "the foreign paste",
    );
    assert_eq!(data, b"{\"scene\":1}");
    assert_eq!(mime.recognized(), None, "not a format the engine knows");
    assert_eq!(mime.as_str(), "application/vnd.some-editor.scene+json");

    // A format nobody offered is an answer, not an error, and not a hang.
    let missing = session
        .shell
        .clipboard_request(window, crcbl_shell::MimeType::UriList)
        .expect("clipboard capability");
    pump_pair(&mut session, &mut peer, "the empty answer", |ours, _| {
        ours.clipboard_answer(missing).is_some()
    });
    assert_eq!(
        session.clipboard_answer(missing).expect("answered").1,
        crcbl_shell::ClipboardContent::Empty,
        "the clipboard is readable and holds no uri-list — an answer, not a failure"
    );

    drop(input);
    peer.shell.destroy_window(peer_window).expect("destroy");
    session.shell.destroy_window(window).expect("destroy");
}

/// A peer that takes the descriptor and never writes must not stall the frame
/// loop — and must eventually answer.
///
/// This is the failure a blocking `read` on the event-loop thread turns into a
/// hang, and there is no protocol event for it: the transfer is over a pipe the
/// compositor only brokered.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn a_peer_that_never_writes_does_not_block_the_event_loop() {
    let mut session = Session::open();
    let (window, input) = session.with_keyboard("crcbl e2e stall");

    let mut peer = Session::open();
    let peer_window = peer.mapped_peer_window("crcbl e2e stall peer");
    peer.shell
        .clipboard_offer(
            peer_window,
            &[crcbl_shell::ClipboardOffer::text("never delivered")],
        )
        .expect("the peer claims the selection");
    peer.pump();

    focus_app(APP_ID);
    pump_pair(&mut session, &mut peer, "focus to come back", |ours, _| {
        ours.shell
            .window_state(window)
            .is_ok_and(|state| state.focused)
    });

    // From here the peer is never pumped again: its `wl_data_source.send`
    // arrives and is never serviced, so nothing is ever written to the pipe.
    let request = session
        .shell
        .clipboard_request(window, crcbl_shell::MimeType::TextUtf8)
        .expect("clipboard capability");

    session.slowest_pump = Duration::ZERO;
    let deadline = Instant::now() + Duration::from_secs(8);
    while session.clipboard_answer(request).is_none() {
        session.pump();
        assert!(
            Instant::now() < deadline,
            "a stalled transfer must answer rather than staying outstanding forever"
        );
        // A short blocking wait, which is what an editor idling at zero frames
        // per second does. It must not swallow the transfer's deadline.
        session.shell.wait_events(Some(Duration::from_millis(20)));
    }
    assert!(
        session.slowest_pump < SLOWEST_PUMP,
        "no single pump may wait on the peer; the slowest took {:?}",
        session.slowest_pump
    );
    assert_eq!(
        session.clipboard_answer(request).expect("answered").1,
        crcbl_shell::ClipboardContent::Unavailable,
        "a transfer that never delivered is a failure, not an empty clipboard — \
         there is something on it, we just could not get it"
    );

    drop(input);
    peer.shell.destroy_window(peer_window).expect("destroy");
    session.shell.destroy_window(window).expect("destroy");
}

/// A drop delivers a real path, parsed out of a `text/uri-list`.
///
/// The drag is started by [`DragSource`], which is harness scaffolding rather
/// than shell — see its docs for why the drag *source* is not in this slice.
/// The payload is transferred over a pipe between two objects on the same
/// connection, which is also the self-transfer case that deadlocks a backend
/// reading on its event-loop thread.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn a_drop_delivers_a_path_parsed_out_of_a_uri_list() {
    let mut session = Session::open();
    let (window, input) = session.dropping_window("crcbl e2e drop", true);
    let mut drag = DragSource::attach(&*session.shell, window).expect("drag origin");

    // The implicit grab: a press over our own surface, which is what a
    // compositor requires before it will start a drag at all.
    input.move_to(400, 300, LAYOUT_SIZE);
    input.button(evdev::BTN_LEFT, true);
    session.pump_until("the button press to reach the drag origin", |_| {
        drag.press_serial() != 0
    });

    // Two files and a comment line, with a percent-encoded space: what a file
    // manager sends, rather than what is convenient to parse.
    let uri_list = b"#dropped\r\nfile:///tmp/crcbl%20e2e.ron\r\nfile:///tmp/second.png\r\n";
    drag.start(&*session.shell, window, c"text/uri-list", uri_list)
        .expect("start_drag");
    session.settle(Duration::from_millis(200));

    // Move under the grab so the compositor sends `enter`/`motion`, then let go.
    input.move_to(900, 500, LAYOUT_SIZE);
    session.settle(Duration::from_millis(100));
    input.button(evdev::BTN_LEFT, false);

    session.pump_until("the dropped files", |session| session.drops().len() >= 2);
    let drops = session.drops();
    assert_eq!(
        drops[0].0,
        std::path::PathBuf::from("/tmp/crcbl e2e.ron"),
        "percent-encoding is decoded and the comment line is not a file"
    );
    assert_eq!(drops[1].0, std::path::PathBuf::from("/tmp/second.png"));
    let position = drops[0].1.expect("a drop has a position");
    assert!(
        position.x > 0.0 && position.y > 0.0,
        "the drop position is where the pointer was, in window pixels: {position:?}"
    );
    assert!(
        drag.was_asked_for_data(),
        "the source was asked for the payload, so the transfer was real"
    );

    drop(drag);
    drop(input);
    session.shell.destroy_window(window).expect("destroy");
}

/// A window that did not ask for drops does not get them.
///
/// `WindowDesc::accept_drops` is off by default, and the reason it is a request
/// rather than a note is here: the source is told we accept nothing, so its
/// cursor says so, and the payload is never even read.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn a_window_that_did_not_ask_for_drops_receives_none() {
    let mut session = Session::open();
    let (window, input) = session.dropping_window("crcbl e2e no drop", false);
    let mut drag = DragSource::attach(&*session.shell, window).expect("drag origin");

    input.move_to(400, 300, LAYOUT_SIZE);
    input.button(evdev::BTN_LEFT, true);
    session.pump_until("the button press to reach the drag origin", |_| {
        drag.press_serial() != 0
    });
    drag.start(
        &*session.shell,
        window,
        c"text/uri-list",
        b"file:///tmp/rejected.ron\r\n",
    )
    .expect("start_drag");
    session.settle(Duration::from_millis(200));
    input.move_to(900, 500, LAYOUT_SIZE);
    session.settle(Duration::from_millis(100));
    input.button(evdev::BTN_LEFT, false);

    // The only way to assert that something does *not* happen is to wait.
    session.settle(Duration::from_millis(800));
    assert!(
        session.drops().is_empty(),
        "a window without accept_drops must not receive DroppedFile: {:?}",
        session.drops()
    );
    assert!(
        !drag.was_asked_for_data(),
        "and the payload must never even be requested"
    );

    drop(drag);
    drop(input);
    session.shell.destroy_window(window).expect("destroy");
}

/// Pasting our **own** selection, which is the case that deadlocks a backend
/// that reads on the event-loop thread.
///
/// The compositor asks *this* client for the bytes, over a pipe *this* client
/// is reading, on the connection it is pumping. A blocking read waits for a
/// write that only a later pump could perform, and a blocking write waits for a
/// read that only a later pump could perform; the payload here is eight times
/// the size of a pipe buffer, so both halves have to be interleaved for it to
/// complete at all. The windowing rules' clipboard notes
/// (`docs/backends.md`) name the same hazard for X11, where the owner answering its own `ConvertSelection` is the
/// textbook deadlock.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn a_client_can_paste_its_own_selection_without_deadlocking() {
    let mut session = Session::open();
    let (window, input) = session.with_keyboard("crcbl e2e self paste");

    // 512 KiB — a Linux pipe holds 64.
    let payload: String = core::iter::repeat_n("crcbl", 512 * 1024 / 5 + 1).collect();
    session
        .shell
        .clipboard_offer(window, &[crcbl_shell::ClipboardOffer::text(&payload)])
        .expect("claiming the selection");
    session.pump();

    session.slowest_pump = Duration::ZERO;
    let (mime, data) = paste_bytes(
        &mut session,
        None,
        window,
        crcbl_shell::MimeType::TextUtf8,
        "our own selection, pasted back",
    );
    assert_eq!(
        data.len(),
        payload.len(),
        "every byte came back, across as many pipe-fulls as it took"
    );
    assert_eq!(data, payload.as_bytes());
    assert!(mime.matches(crcbl_shell::MimeType::TextUtf8));
    assert!(
        session.slowest_pump < SLOWEST_PUMP,
        "no single pump may stall on the transfer; the slowest took {:?}",
        session.slowest_pump
    );

    drop(input);
    session.shell.destroy_window(window).expect("destroy");
}

/// A read issued while another client has focus is **held** until focus comes
/// back, and then answered with the bytes.
///
/// This is the exact race that used to be papered over by a retry loop in the
/// suite, driven deliberately instead: at the moment of asking, this client
/// cannot see the clipboard at all, and the seam's obligation 5 is that the
/// request waits rather than being answered "there is nothing to paste".
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn a_read_issued_before_the_clipboard_is_readable_is_held_not_answered_empty() {
    let mut session = Session::open();
    let (window, input) = session.with_keyboard("crcbl e2e held");

    let mut peer = Session::open();
    let peer_window = peer.mapped_peer_window("crcbl e2e held peer");
    peer.shell
        .clipboard_offer(
            peer_window,
            &[crcbl_shell::ClipboardOffer::text("published while focused")],
        )
        .expect("the peer claims the selection");
    peer.pump();

    // The peer has focus, so this client is not told what is on the clipboard.
    // The seam says so out loud rather than leaving it to be discovered.
    pump_pair(
        &mut session,
        &mut peer,
        "focus to move to the peer",
        |ours, _| !ours.shell.clipboard_readable(window),
    );
    assert!(
        !session.shell.clipboard_readable(window),
        "a background window cannot read the Wayland clipboard"
    );

    let request = session
        .shell
        .clipboard_request(window, crcbl_shell::MimeType::TextUtf8)
        .expect("a read is still accepted — it is held, not refused");
    // Held: several frames go by with no answer at all. Answering `Empty` here
    // would be the lie the whole revision exists to prevent.
    for _ in 0..10 {
        session.pump();
        peer.pump();
        assert!(
            session.clipboard_answer(request).is_none(),
            "an unreadable clipboard must not be answered as an empty one"
        );
        session.shell.wait_events(Some(Duration::from_millis(5)));
    }

    // Focus returns — which is all that was missing — and the *same* request
    // answers, with no second request from the caller.
    focus_app(APP_ID);
    pump_pair(
        &mut session,
        &mut peer,
        "the held read to answer",
        |ours, _| ours.clipboard_answer(request).is_some(),
    );
    let (_, content) = session.clipboard_answer(request).expect("answered");
    assert_eq!(
        content.bytes(),
        Some(&b"published while focused"[..]),
        "the held request was answered with the bytes, not with Empty"
    );
    assert!(
        session.shell.clipboard_readable(window),
        "and the clipboard reads as readable again"
    );

    drop(input);
    peer.shell.destroy_window(peer_window).expect("destroy");
    session.shell.destroy_window(window).expect("destroy");
}

/// Claiming the clipboard without an input serial is refused by name.
///
/// Not a bug and not a backend quirk: a Wayland client may not take the
/// selection without a serial from real user input, which is what stops a
/// background process stealing the clipboard. The seam has a named error for it
/// so that a caller can tell "ask the user to press the key again" apart from
/// "this is broken", and so that an X11 backend which never returns it is
/// obviously correct.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn claiming_the_clipboard_without_user_input_is_refused_by_name() {
    let mut session = Session::open();
    // A window that exists and has never been touched: no key, no button, so
    // no serial on any seat.
    let window = session.create(&desc("crcbl e2e serial", LogicalSize::new(320.0, 240.0)));
    session.pump_until("the first configure", |session| {
        session.size(window).is_some()
    });

    let refused = session
        .shell
        .clipboard_offer(window, &[crcbl_shell::ClipboardOffer::text("stolen")]);
    assert!(
        matches!(refused, Err(ShellError::NeedsUserInteraction { .. })),
        "expected a named refusal, got {refused:?}"
    );

    session.shell.destroy_window(window).expect("destroy");
}

/// A peer that asks for the selection more times than this client will hold
/// payloads for is **answered every time** — and the requests past the cap are
/// answered with nothing.
///
/// `fd::Writes::push` refuses the *newest* payload once
/// [`MAX_PENDING_CLIPBOARD_WRITES`] are in flight and drops its `Writing`,
/// which closes the descriptor the compositor brokered. The peer reads
/// end-of-file with no bytes before it.
///
/// **The empty answer is the correct behaviour, not a bug**, and the two
/// alternatives are what make it so: a request left unanswered leaves the peer
/// blocked on a pipe until its own timeout, and evicting an *older* payload
/// instead would truncate a paste that was already arriving. What the cap
/// exists for is that the peer decides how many times to ask, so answering
/// faithfully multiplies this selection by another process's descriptor limit.
///
/// Which answer is which, and why each half is here:
///
/// * The first [`MAX_PENDING_CLIPBOARD_WRITES`] requests come back with every
///   byte of the selection. Without that half, a test where *nothing* was
///   delivered would pass just as well as one where the cap worked.
/// * The one past the cap comes back `Bytes` and **empty** — deliberately not
///   [`crcbl_shell::ClipboardContent::Empty`], which would mean the clipboard
///   does not hold this format and would be the answer if the request had
///   never become a `receive` at all, and not `Unavailable`, which would mean
///   the transfer broke.
/// * It comes back **first**, before any of the full ones. Its descriptor was
///   closed at the instant it was refused, while the other payloads were one
///   pipe-full into a selection that takes many. An empty answer arriving
///   *after* a full one would be a request that reached the owner late and was
///   accepted into a slot a finished payload had freed — an empty answer for a
///   different reason.
/// * And a paste issued after the storm drains comes back whole, so the cap is
///   a refusal while the list is full rather than a source this broke.
///
/// The concurrency is the point, and it is why this is not a loop around
/// [`paste_bytes`]: that asks once and waits, so it never has two payloads in
/// flight. Here every `wl_data_offer.receive` is issued before either client
/// is pumped again, and the two [`roundtrip`](crcbl_shell::wayland_test_support::roundtrip)s
/// are what make the order between the two connections a fact rather than a race.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn a_peer_asking_past_the_pending_write_cap_is_answered_with_nothing() {
    let mut session = Session::open();
    let (window, input) = session.with_keyboard("crcbl e2e write cap");

    // Bigger than a pipe, which is what keeps the payloads *pending*: one that
    // fitted would be written whole on the owner's first pass, finish, and
    // leave the list — freeing the slot this test needs filled. A Linux pipe
    // holds 64 KiB, so this is eight pipe-fulls.
    const PIPE_CAPACITY: usize = 64 * 1024;
    let payload: String = core::iter::repeat_n("crcbl", 8 * PIPE_CAPACITY / 5 + 1).collect();
    session
        .shell
        .clipboard_offer(window, &[crcbl_shell::ClipboardOffer::text(&payload)])
        .expect("claiming the selection");
    session.pump();

    let mut peer = Session::open();
    let peer_window = peer.mapped_peer_window("crcbl e2e write cap peer");
    // Readable *before* the first request, so every one of them issues a
    // `receive` on the spot. A request made while the clipboard is not readable
    // is held instead — see
    // `a_read_issued_before_the_clipboard_is_readable_is_held_not_answered_empty`
    // — and a held read is one that never reaches the cap at all.
    pump_pair(
        &mut session,
        &mut peer,
        "the peer to be told what is on the clipboard",
        |_, peer| peer.shell.clipboard_readable(peer_window),
    );

    session.slowest_pump = Duration::ZERO;
    peer.slowest_pump = Duration::ZERO;

    // One more than the cap, and every one of them issued before either client
    // is pumped: this is the shape the bound is about — several payloads in
    // flight at once — and a pump in this loop would let the peer drain a pipe.
    let requests: Vec<crcbl_shell::ClipboardRequestId> = (0..=MAX_PENDING_CLIPBOARD_WRITES)
        .map(|_| {
            peer.shell
                .clipboard_request(peer_window, crcbl_shell::MimeType::TextUtf8)
                .expect("clipboard capability")
        })
        .collect();
    assert_eq!(requests.len(), MAX_PENDING_CLIPBOARD_WRITES + 1);

    // The compositor has now processed all of them, so every
    // `wl_data_source.send` they produce is queued on the owner's connection…
    crcbl_shell::wayland_test_support::roundtrip(&*peer.shell, peer_window)
        .expect("peer roundtrip");
    // …and the owner has dispatched all of them into its event sink, so the
    // single pump below pushes every one through the cap in one batch. Without
    // this pair the test would be waiting on the compositor's scheduling to
    // deliver the last request before the peer starts draining, which is a race
    // rather than a test.
    crcbl_shell::wayland_test_support::roundtrip(&*session.shell, window).expect("owner roundtrip");
    session.pump();

    pump_pair(
        &mut session,
        &mut peer,
        "every clipboard request to be answered",
        |_, peer| {
            requests
                .iter()
                .all(|request| peer.clipboard_answer(*request).is_some())
        },
    );

    // Within the cap: the whole selection, every time.
    for (index, request) in requests[..MAX_PENDING_CLIPBOARD_WRITES].iter().enumerate() {
        let (mime, content) = peer.clipboard_answer(*request).expect("answered");
        assert_eq!(
            content.bytes().map(<[u8]>::len),
            Some(payload.len()),
            "request {index} is within the cap and must carry the whole selection, \
             got {} of {} bytes",
            content.bytes().map_or(0, <[u8]>::len),
            payload.len()
        );
        assert!(
            content.bytes() == Some(payload.as_bytes()),
            "request {index} came back the right length and the wrong bytes"
        );
        assert!(mime.matches(crcbl_shell::MimeType::TextUtf8));
    }

    // Past it: an answer, and an empty one.
    let refused = *requests.last().expect("one past the cap");
    let (mime, content) = peer.clipboard_answer(refused).expect("answered");
    assert!(
        matches!(&content, crcbl_shell::ClipboardContent::Bytes(bytes) if bytes.is_empty()),
        "the request past the cap is answered with a completed read of nothing — \
         Empty would mean the clipboard does not hold this format, and Unavailable \
         would mean the transfer broke; got {} carrying {} bytes",
        content.name(),
        content.bytes().map_or(0, <[u8]>::len)
    );
    assert!(
        mime.matches(crcbl_shell::MimeType::TextUtf8),
        "and it is answered on the format the peer asked for, which only a real \
         `receive` against a live offer produces: a request that never got that \
         far would have been answered Empty without one"
    );

    // The refusal closed its descriptor at push time, so its end-of-file was
    // waiting before the peer read a byte; the payloads that were accepted take
    // many pipe-fulls. So the empty answer is the *first* one, and one that
    // arrived later would be a request accepted into a freed slot instead.
    let arrivals: Vec<crcbl_shell::ClipboardRequestId> = peer
        .events
        .iter()
        .filter_map(|event| match event {
            ShellEvent::ClipboardData { request, .. } => Some(*request),
            _ => None,
        })
        .collect();
    assert_eq!(
        arrivals.first(),
        Some(&refused),
        "the refused request must answer before any accepted one; arrivals: {arrivals:?}, \
         refused: {refused:?}"
    );

    // The cap refuses while the list is full. It does not damage the selection:
    // with the storm drained, an ordinary paste is whole again.
    let (_, after) = paste_bytes(
        &mut peer,
        Some(&mut session),
        peer_window,
        crcbl_shell::MimeType::TextUtf8,
        "a paste after the storm cleared",
    );
    assert!(
        after == payload.as_bytes(),
        "the selection survived the refusal: got {} bytes of {}",
        after.len(),
        payload.len()
    );

    // And none of it was done by blocking the frame loop — a cap that answered
    // by waiting for a slot would show up here rather than in the bytes.
    assert!(
        session.slowest_pump < SLOWEST_PUMP && peer.slowest_pump < SLOWEST_PUMP,
        "no single pump may wait on the peer; ours {:?}, peer {:?}",
        session.slowest_pump,
        peer.slowest_pump
    );

    drop(input);
    peer.shell.destroy_window(peer_window).expect("destroy");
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

/// An `app_id` the sway config does **not** float, so the window tiles and its
/// size is the workspace's usable area: the one place a client can see another
/// surface's exclusive zone, and whether a destroyed window really left.
///
/// Not a suffix of [`APP_ID`]: sway's criteria are unanchored regular
/// expressions, so anything containing `sh.kryptic.crcbl.e2e` would float too.
const TILED_APP_ID: &str = "sh.kryptic.crcbl.tiled-e2e";

fn tiled(title: &str) -> WindowDesc<'_> {
    WindowDesc {
        title,
        app_id: TILED_APP_ID,
        size: LogicalSize::new(640.0, 360.0),
        ..WindowDesc::default()
    }
}

/// A panel descriptor, with everything else at its default.
fn panel<'a>(title: &'a str, size: LogicalSize, panel: PanelDesc<'a>) -> WindowDesc<'a> {
    WindowDesc {
        title,
        app_id: APP_ID,
        size,
        role: WindowRole::Panel(panel),
        ..WindowDesc::default()
    }
}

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
