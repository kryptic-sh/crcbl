//! The session and what the subjects share.

use std::time::{
    Duration,
    Instant,
};

use crcbl_shell::{
    ButtonState,
    ClipboardContent,
    KeyCode,
    Keysym,
    LogicalSize,
    Shell,
    ShellBackend,
    ShellEvent,
    SurfaceTarget,
    WindowDesc,
    WindowId,
};

use super::desktop;

/// How long any single wait may take before the test fails.
///
/// Generous on purpose. A `windows-latest` runner shares its cores and is
/// roughly half the speed of a Linux one, and a deadline tight enough to notice
/// that is a deadline that reports the runner rather than the backend. Bounded
/// all the same, and bounded *here*: nextest reports a test as SLOW at 60s and
/// kills it at 4× that, so a wait that expires inside this suite fails with a
/// message naming what never happened, while one left to nextest is a SIGKILL
/// with no context at all.
pub(super) const WAIT: Duration = Duration::from_secs(20);

/// How long [`Session::foreground`] may go on asking before the desktop is
/// judged to be refusing.
///
/// Deliberately a fraction of [`WAIT`]: nothing is being waited *for* here — the
/// window station answers the request on the turn it is made — so the only thing
/// a long deadline buys is a window that is still being shown, and the only
/// thing it costs is a CI job spending a minute repeating one refusal. See
/// [`Session::foreground`], which is where that bill was paid.
const FOREGROUND_WAIT: Duration = Duration::from_secs(4);

/// The window size every test here asks for.
///
/// Deliberately small: the runner's desktop is 1024×768, so the default
/// 1280×720 does not fit on it and a borderless flip would have nowhere to go
/// that is bigger than where it started.
pub(super) const SIZE: LogicalSize = LogicalSize::new(400.0, 300.0);

// ---------------------------------------------------------------------------
// The session
// ---------------------------------------------------------------------------

/// A shell and everything it has produced.
pub(super) struct Session {
    pub(super) shell: Box<dyn Shell>,
    pub(super) events: Vec<ShellEvent>,
    /// Every window [`window`](Self::window) created, so [`Drop`] can destroy
    /// them.
    ///
    /// A process that exits with windows still up leaves the desktop's idea of
    /// the foreground pointing at handles that are gone, and the next test's
    /// process then cannot take it. That is the Windows shape of the tail of
    /// failures the X11 suite had — each test passing alone and failing in a
    /// full run — and the cure is the same: put everything back.
    pub(super) windows: Vec<WindowId>,
    /// The longest any single [`pump`](Self::pump) has taken.
    pub(super) slowest_pump: Duration,
    /// How many times [`pump`](Self::pump) has been called.
    ///
    /// The load-independent half of the same question. Win32's clipboard is
    /// content rather than ownership, so a read is answered *inside*
    /// `clipboard_request` and the answer is delivered on the very next pump —
    /// a count of one, on an idle machine and on a runner with nothing left to
    /// give alike.
    pub(super) pumps: u32,
    /// The foreground lock timeout as it was before this session lowered it, to
    /// be put back on the way out.
    ///
    /// The setting is **session-global** rather than per-process, so it outlives
    /// the test that changed it: on a CI runner that is free, and on a
    /// developer's own desktop it is their machine's focus-stealing protection
    /// left switched off by a test suite. `None` means the system would not say
    /// what the old value was, and then there is nothing to restore.
    previous_lock_timeout: Option<u32>,
}

impl Session {
    pub(super) fn open() -> Self {
        let shell = crcbl_shell::open_backend(ShellBackend::Win32).expect(
            "opening the Win32 shell needs a usable window station; a failure here is the \
             runner's answer to whether it has one",
        );
        assert_eq!(shell.backend(), ShellBackend::Win32);
        Self {
            shell,
            events: Vec::new(),
            windows: Vec::new(),
            slowest_pump: Duration::ZERO,
            pumps: 0,
            // Lowered here rather than inside `foreground`, because the lock is
            // a property of the *session* and not of a window: doing it once per
            // process is enough, and doing it before any window exists means the
            // very first request is already made under the relaxed rule. See
            // `desktop::take_foreground` for what the lock is and why this is
            // only one of the two levers against it.
            previous_lock_timeout: desktop::unlock_foreground(0),
        }
    }

    /// One turn of the loop.
    pub(super) fn pump(&mut self) {
        let started = Instant::now();
        let events = &mut self.events;
        self.shell.pump(&mut |event| events.push(event));
        self.slowest_pump = self.slowest_pump.max(started.elapsed());
        self.pumps += 1;
    }

    /// Pumps until `ready`, or fails naming what never happened.
    ///
    /// A deadline and a poll, never a fixed sleep, which
    /// `docs/process.md` makes the rule for anything asynchronous. Here
    /// the asynchronous thing is usually *another process* — a helper injecting
    /// input, or the desktop deciding who is in front — which is the case the
    /// rule was written for.
    pub(super) fn pump_until(&mut self, what: &str, mut ready: impl FnMut(&mut Self) -> bool) {
        let deadline = Instant::now() + WAIT;
        loop {
            self.pump();
            if ready(self) {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "timed out after {WAIT:?} waiting for {what}; the queue holds {:#06x}, the \
                 foreground window is {}, we are {}, and the events so far are {:?}",
                desktop::queue_status(),
                desktop::describe(desktop::foreground_window()),
                desktop::ours(),
                self.names()
            );
            // Also exercises `ShellCaps::EVENT_WAIT`: a backend that claimed it
            // and did not block would spin this loop, and one that blocked
            // forever would never reach the deadline check.
            self.shell.wait_events(Some(Duration::from_millis(10)));
        }
    }

    /// Pumps until the desktop has stopped producing events.
    ///
    /// **The runner's desktop is not idle.** Showing a window under a real
    /// cursor produces motion, the system decides the foreground on its own
    /// schedule, and a window that has just been created is still being
    /// configured. A test that started measuring at the first configure counts
    /// all of that as its own result.
    ///
    /// There is no message that says "the desktop has finished", so quiet is the
    /// only available definition, and it fails rather than returning when the
    /// desktop never goes quiet — a desktop that never stops talking is a
    /// finding, not something to wait out.
    pub(super) fn settle(&mut self) {
        /// Consecutive silent pumps that count as quiet. Each is followed by a
        /// 10 ms wait, so this is a tenth of a second of nothing.
        const QUIET_TURNS: u32 = 10;
        let deadline = Instant::now() + WAIT;
        let mut quiet = 0;
        while quiet < QUIET_TURNS {
            let before = self.events.len();
            self.pump();
            if self.events.len() == before {
                quiet += 1;
            } else {
                quiet = 0;
            }
            assert!(
                Instant::now() < deadline,
                "the desktop never went quiet; the queue holds {:#06x} and the events so far \
                 are {:?}",
                desktop::queue_status(),
                self.names()
            );
            self.shell.wait_events(Some(Duration::from_millis(10)));
        }
    }

    /// Creates a window, waits for its first configuration, and lets the
    /// desktop settle around it.
    pub(super) fn window(&mut self, title: &str) -> WindowId {
        self.window_with(&WindowDesc {
            title,
            app_id: "sh.kryptic.crcbl.e2e",
            size: SIZE,
            ..WindowDesc::default()
        })
    }

    /// The same, for a test that needs a descriptor of its own.
    pub(super) fn window_with(&mut self, desc: &WindowDesc<'_>) -> WindowId {
        let window = self.shell.create_window(desc).expect("create_window");
        self.windows.push(window);
        self.pump_until("the first configuration", |session| {
            session
                .shell
                .window_state(window)
                .is_ok_and(|state| state.is_configured())
        });
        if desc.visible {
            self.settle();
        }
        window
    }

    /// The window's `HWND`, which is how the desktop names it.
    pub(super) fn hwnd(&self, window: WindowId) -> desktop::Handle {
        match self.shell.surface_target(window).expect("surface target") {
            SurfaceTarget::Win32 { hwnd, .. } => hwnd.as_ptr(),
            other => panic!(
                "the Win32 backend produced a {} target",
                other.platform_name()
            ),
        }
    }

    /// Puts a window in front and waits for the shell to agree it has the
    /// keyboard.
    ///
    /// Both halves matter and they are different facts. The **foreground** is
    /// what `SendInput` follows, so without it an injected keystroke goes to
    /// somebody else's window; the shell's own `focused` is what says the
    /// `WM_SETFOCUS` reached the window procedure and was translated. A test
    /// that waited for one and assumed the other would report the wrong one of
    /// the two as broken.
    ///
    /// Asked once per turn rather than once: `SetForegroundWindow` is refused
    /// while another process still owns the foreground, and one refusal must not
    /// decide a test.
    ///
    /// # Its own deadline, and a shorter one
    ///
    /// [`WAIT`] is twenty seconds because the things it waits on are *other
    /// processes* — a helper injecting a keystroke, the desktop settling — and a
    /// slow runner must not read as a broken backend. **Taking the foreground is
    /// not one of those.** The grant is decided by the window station on the turn
    /// it is asked for, against rules that do not change while this loop spins;
    /// twenty seconds of asking is the same refusal four hundred times over. The
    /// first CI run of this suite spent sixty seconds across three tests learning
    /// nothing that the first second did not already say, so this waits long
    /// enough to cover a window that is still being shown and no longer.
    ///
    /// A refusal that survives the deadline is a **finding about the runner**,
    /// and it fails carrying the evidence to act on it: which window holds the
    /// foreground and whose it is, whether the lock timeout took, and whether the
    /// shell believes it has the keyboard. What it must not do is pass — the
    /// tests that call this inject input, and input follows the foreground, so a
    /// session that skipped it would assert against a keystroke that went to
    /// somebody else's window.
    pub(super) fn foreground(&mut self, window: WindowId) {
        let hwnd = self.hwnd(window);
        let deadline = Instant::now() + FOREGROUND_WAIT;
        loop {
            self.pump();
            let in_front = desktop::take_foreground(hwnd);
            let focused = self
                .shell
                .window_state(window)
                .is_ok_and(|state| state.focused);
            if in_front && focused {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "the desktop would not give {hwnd:?} the foreground within {FOREGROUND_WAIT:?}: \
                 it is on {}, we are {}, the lock timeout reads {:?} ms after asking for 0, the \
                 shell says focused={focused}, the queue holds {:#06x} and the events so far are \
                 {:?}.\nA timeout of 0 with the foreground still elsewhere means the lock is not \
                 what is refusing and `SetForegroundWindow` is being denied for another reason; \
                 anything else means SPI_SETFOREGROUNDLOCKTIMEOUT was itself refused, which it is \
                 documented to be for a process that cannot already take the foreground. Either \
                 way this test cannot inject input at its own window on this runner.",
                desktop::describe(desktop::foreground_window()),
                desktop::ours(),
                desktop::foreground_lock_timeout(),
                desktop::queue_status(),
                self.names(),
            );
            self.shell.wait_events(Some(Duration::from_millis(10)));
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

    /// Every key event delivered so far, flattened for assertion.
    pub(super) fn keys(&self) -> Vec<(u32, Option<KeyCode>, Keysym, ButtonState, bool)> {
        self.events
            .iter()
            .filter_map(|event| match event {
                ShellEvent::Key {
                    scancode,
                    key_code,
                    keysym,
                    state,
                    repeat,
                    ..
                } => Some((scancode.0, *key_code, *keysym, *state, *repeat)),
                _ => None,
            })
            .collect()
    }

    /// The one `ClipboardData` answering `request`, waiting for it to arrive.
    pub(super) fn clipboard_answer(
        &mut self,
        request: crcbl_shell::ClipboardRequestId,
    ) -> (crcbl_shell::ReceivedMime, ClipboardContent) {
        self.pump_until("the clipboard answer", |session| {
            session.events.iter().any(|event| {
                matches!(event, ShellEvent::ClipboardData { request: got, .. } if *got == request)
            })
        });
        let mut answers = self.events.iter().filter_map(|event| match event {
            ShellEvent::ClipboardData {
                request: got,
                mime,
                content,
                ..
            } if *got == request => Some((mime.clone(), content.clone())),
            _ => None,
        });
        let answer = answers.next().expect("just waited for it");
        assert!(
            answers.next().is_none(),
            "obligation 4: exactly one answer per accepted request"
        );
        answer
    }
}

impl Drop for Session {
    /// Destroys everything this session opened.
    ///
    /// Failures are ignored on purpose: a test that already destroyed its window
    /// — or one panicking its way out with a stale handle — must not turn a real
    /// assertion failure into a confusing second panic while unwinding.
    fn drop(&mut self) {
        for window in core::mem::take(&mut self.windows) {
            let _ = self.shell.set_visible(window, false);
            let _ = self.shell.destroy_window(window);
        }
        // Give the procedure the `WM_DESTROY`s before the process goes, so the
        // desktop is not left holding the foreground for a window that no longer
        // exists.
        self.shell.pump(&mut |_| {});
        // And put the desktop's focus-stealing protection back, for the machine
        // that is not a CI runner. Ignored on purpose, like everything else on
        // this path.
        if let Some(previous) = self.previous_lock_timeout {
            let _ = desktop::unlock_foreground(previous);
        }
    }
}
