//! The session, descriptors and compositor commands the subjects share.

use std::time::{
    Duration,
    Instant,
};

use crcbl_shell::wayland_test_support::VirtualInput;
use crcbl_shell::{
    ButtonState,
    DisplayMode,
    KeyCode,
    Keysym,
    LogicalSize,
    Modifiers,
    MonitorInfo,
    PanelDesc,
    PhysicalSize,
    Shell,
    ShellBackend,
    ShellError,
    ShellEvent,
    WindowDesc,
    WindowId,
    WindowRole,
};

/// evdev codes, from `linux/input-event-codes.h`. Spelled out rather than
/// imported so the test states the number the wire actually carries.
pub(super) mod evdev {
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
/// `slow-timeout`, so a hang is reported by this suite — naming what it was
/// waiting for and what it saw — rather than by a SIGKILL with no context.
pub(super) const WAIT: Duration = Duration::from_secs(10);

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
pub(super) const SLOWEST_PUMP: Duration = Duration::from_millis(1_500);

/// The `app_id` the sway config matches on to float the window. Changing it
/// here without changing `wayland-e2e-sway.conf` makes the borderless test
/// vacuous, since a tiled window already fills the output.
pub(super) const APP_ID: &str = "sh.kryptic.crcbl.e2e";

/// The first output declared in `wayland-e2e-sway.conf`, which is the one the
/// focused workspace is pinned to and therefore the one every window opens on.
pub(super) const OUTPUT_SIZE: PhysicalSize = PhysicalSize::new(1920, 1080);

/// The name of that output. Positions in `monitors()` are the compositor's
/// order, not the config's, so a test that wants a *particular* display asks
/// for it by name.
pub(super) const OUTPUT_NAME: &str = "HEADLESS-1";

/// The second output, deliberately a different size — see the config for why.
pub(super) const SECOND_OUTPUT_SIZE: PhysicalSize = PhysicalSize::new(1280, 720);

/// Its name.
pub(super) const SECOND_OUTPUT_NAME: &str = "HEADLESS-2";

/// Where the second output starts, which is the first one's width.
pub(super) const SECOND_OUTPUT_X: i32 = 1920;

/// The two outputs side by side, which is the space an absolute pointer motion
/// is expressed in — **not** one output's size. See
/// [`VirtualInput::move_to`](crcbl_shell::wayland_test_support::VirtualInput).
pub(super) const LAYOUT_SIZE: PhysicalSize = PhysicalSize::new(
    OUTPUT_SIZE.width + SECOND_OUTPUT_SIZE.width,
    OUTPUT_SIZE.height,
);

/// A shell plus the events it has produced, with a polling helper.
pub(super) struct Session {
    pub(super) shell: Box<dyn Shell>,
    pub(super) events: Vec<ShellEvent>,
    /// The longest any single [`pump`](Self::pump) has taken.
    ///
    /// `Shell::pump` promises to be finite and non-blocking, and the clipboard
    /// is the first thing in this backend that could break that promise — it
    /// reads a pipe another application writes. Recording it here means every
    /// test that pastes is also a test that the frame loop kept running.
    pub(super) slowest_pump: Duration,
    /// The windows [`map`](Self::map) gave a buffer, which every resize maps
    /// again at the new size — what a client that draws does, and what the
    /// backend leaves the commit of a resized surface on screen to.
    mapped: Vec<WindowId>,
}

impl Session {
    pub(super) fn open() -> Self {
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

    pub(super) fn pump(&mut self) {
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
    pub(super) fn map(&mut self, window: WindowId) {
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
    pub(super) fn pump_until(&mut self, what: &str, ready: impl Fn(&Self) -> bool) {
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

    pub(super) fn names(&self) -> Vec<&'static str> {
        self.events.iter().map(ShellEvent::name).collect()
    }

    pub(super) fn take_names(&mut self) -> Vec<&'static str> {
        let names = self.names();
        self.events.clear();
        names
    }

    pub(super) fn size(&self, window: WindowId) -> Option<PhysicalSize> {
        self.shell.window_state(window).expect("live window").size()
    }

    /// The monitor the compositor calls `name`.
    ///
    /// **By name, never by index.** `monitors()` is in the order the compositor
    /// advertised its outputs, which is not the order the config declares them:
    /// with two `HEADLESS` outputs, `monitors()[0]` is the second one. A test
    /// that indexed was reading whichever display sway happened to bind first.
    pub(super) fn monitor_named(&self, name: &str) -> &MonitorInfo {
        self.shell
            .monitors()
            .iter()
            .find(|monitor| monitor.name == name)
            .unwrap_or_else(|| panic!("the config declares an output called {name}"))
    }

    pub(super) fn create(&mut self, desc: &WindowDesc<'_>) -> WindowId {
        self.shell.create_window(desc).expect("create_window")
    }

    /// Creates a window, waits for the first configure, and maps it.
    ///
    /// Mapping is what puts the window in the compositor's tree, and everything
    /// downstream — a compositor-chosen size, a fullscreen configure, a user
    /// resize, a close request — depends on it. See
    /// [`crcbl_shell::wayland_test_support`] for why the shell itself must not
    /// do this.
    pub(super) fn create_mapped(&mut self, desc: &WindowDesc<'_>) -> WindowId {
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

pub(super) fn desc<'a>(title: &'a str, size: LogicalSize) -> WindowDesc<'a> {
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
pub(super) enum Compositor {
    Sway,
    Hyprland,
}

pub(super) fn compositor() -> Compositor {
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
pub(super) fn wm_manages(app_id: &str) -> bool {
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
pub(super) fn wm_fullscreen(app_id: &str, on: bool) -> bool {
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
pub(super) fn wm_resize(app_id: &str, width: u32, height: u32) -> bool {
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
pub(super) fn wm_close(app_id: &str) -> bool {
    match compositor() {
        Compositor::Sway => swaymsg(&[&sway_criteria(app_id), "kill"]),
        Compositor::Hyprland => hyprctl_eval(&format!(
            "hl.dispatch(hl.dsp.window.close({{ window = '{}' }}))",
            hyprland_window(app_id),
        )),
    }
}

/// Gives `app_id`'s window the keyboard.
pub(super) fn wm_focus(app_id: &str) -> bool {
    match compositor() {
        Compositor::Sway => swaymsg(&[&sway_criteria(app_id), "focus"]),
        Compositor::Hyprland => hyprctl_eval(&format!(
            "hl.dispatch(hl.dsp.focus({{ window = '{}' }}))",
            hyprland_window(app_id),
        )),
    }
}

/// Powers an output off or on (DPMS).
pub(super) fn wm_output_power(output: &str, on: bool) -> bool {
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
pub(super) fn wm_output_scale(output: &str, scale: &str) -> bool {
    match compositor() {
        Compositor::Sway => swaymsg(&["output", output, "scale", scale]),
        Compositor::Hyprland => {
            hyprctl_eval(&hyprland_monitor(output, &format!(", scale = {scale}")))
        }
    }
}

/// Enables or disables an output, which a client sees as the output being
/// plugged in or unplugged.
pub(super) fn wm_output_enabled(output: &str, on: bool) -> bool {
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
pub(super) fn wm_focus_first_output() -> bool {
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
pub(super) fn wait_for_output(name: &str, restored: impl Fn(&MonitorInfo) -> bool) {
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

impl Session {
    /// A mapped, fullscreen, focused window plus a keyboard and mouse on the
    /// seat.
    ///
    /// Fullscreen because the pointer has to land *somewhere*: a floating
    /// window is placed wherever sway feels like, and a test that moved the
    /// cursor to the middle of the output and hoped would be a flake. A
    /// borderless window covers the output, so the centre is always inside it.
    pub(super) fn with_input(&mut self, title: &str) -> (WindowId, VirtualInput) {
        self.with_input_desc(&desc(title, LogicalSize::new(640.0, 360.0)))
    }

    /// [`with_input`](Self::with_input) for a window that needs a different
    /// descriptor — a drop target, above all.
    pub(super) fn with_input_desc(
        &mut self,
        description: &WindowDesc<'_>,
    ) -> (WindowId, VirtualInput) {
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
    pub(super) fn keys(&self) -> Vec<(Option<KeyCode>, u32, Keysym, ButtonState, bool, Modifiers)> {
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

    pub(super) fn text(&self) -> Vec<String> {
        self.events
            .iter()
            .filter_map(|event| match event {
                ShellEvent::TextCommit { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect()
    }

    /// Every pre-edit so far, with its cursor.
    pub(super) fn preedits(&self) -> Vec<(String, Option<usize>)> {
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
    pub(super) fn settle(&mut self, duration: Duration) {
        let until = Instant::now() + duration;
        while Instant::now() < until {
            self.pump();
            self.shell.wait_events(Some(Duration::from_millis(10)));
        }
    }
}

/// Restores the output's scale when a fractional-scale test is done, however it
/// ends.
pub(super) struct OutputScale;

impl Drop for OutputScale {
    fn drop(&mut self) {
        wm_output_scale(OUTPUT_NAME, "1");
        wait_for_output(OUTPUT_NAME, |monitor| {
            (monitor.scale_factor - 1.0).abs() < 1e-9 && monitor.size() == OUTPUT_SIZE
        });
    }
}

impl Session {
    /// The answer to one [`Shell::clipboard_request`], if it has arrived.
    pub(super) fn clipboard_answer(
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
}

/// An `app_id` the sway config does **not** float, so the window tiles and its
/// size is the workspace's usable area: the one place a client can see another
/// surface's exclusive zone, and whether a destroyed window really left.
///
/// Not a suffix of [`APP_ID`]: sway's criteria are unanchored regular
/// expressions, so anything containing `sh.kryptic.crcbl.e2e` would float too.
pub(super) const TILED_APP_ID: &str = "sh.kryptic.crcbl.tiled-e2e";

pub(super) fn tiled(title: &str) -> WindowDesc<'_> {
    WindowDesc {
        title,
        app_id: TILED_APP_ID,
        size: LogicalSize::new(640.0, 360.0),
        ..WindowDesc::default()
    }
}

/// A panel descriptor, with everything else at its default.
pub(super) fn panel<'a>(title: &'a str, size: LogicalSize, panel: PanelDesc<'a>) -> WindowDesc<'a> {
    WindowDesc {
        title,
        app_id: APP_ID,
        size,
        role: WindowRole::Panel(panel),
        ..WindowDesc::default()
    }
}
