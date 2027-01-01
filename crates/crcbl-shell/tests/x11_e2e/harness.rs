//! The session, its peer client and what the subjects share.

use std::time::{
    Duration,
    Instant,
};

use crcbl_shell::x11_test_support::Peer;
use crcbl_shell::{
    ClipboardContent,
    LogicalSize,
    PhysicalSize,
    Shell,
    ShellBackend,
    ShellCaps,
    ShellEvent,
    SurfaceTarget,
    WindowDesc,
    WindowId,
};

/// X11 keycodes, which are evdev codes plus eight. Spelled out rather than
/// computed so the test states the number the wire actually carries — the same
/// number `xev` prints.
pub(super) mod keycode {
    /// `KEY_A`, evdev 30.
    pub const A: u8 = 38;
    /// `KEY_LEFTSHIFT`, evdev 42.
    pub const LEFT_SHIFT: u8 = 50;
    /// `KEY_CAPSLOCK`, evdev 58.
    pub const CAPS_LOCK: u8 = 66;
    /// `KEY_ESC`, evdev 1.
    pub const ESCAPE: u8 = 9;
    /// `KEY_APOSTROPHE`, evdev 40: `dead_acute` in `us(intl)`.
    pub const APOSTROPHE: u8 = 48;
    /// `KEY_E`, evdev 18.
    pub const E: u8 = 26;
}

/// How long any single wait may take before the test fails.
///
/// Deliberately far larger than anything here needs on an idle machine, where
/// the slowest of these waits is the two-second clipboard deadline the backend
/// is *supposed* to take. A CI runner sharing its cores can be an order of
/// magnitude slower than a dev box and still be perfectly healthy, and a
/// deadline tight enough to notice that is a deadline that reports the runner
/// rather than the backend.
///
/// Bounded all the same, and bounded *here*: nextest reports a test as SLOW at
/// 60s and kills it at 4× that, so a wait that expires inside this suite fails
/// with a message naming what never happened, while one left to nextest is a
/// SIGKILL with no context at all.
pub(super) const WAIT: Duration = Duration::from_secs(20);

/// The most any single [`Session::pump`] may take before the frame loop is
/// judged to have blocked.
///
/// **Not a performance budget**, and it cannot be one: under contention this
/// process can be descheduled in the middle of a `pump` for as long as the
/// scheduler likes, and that says nothing whatever about the backend. What it
/// still catches, cheaply, is the failure it was written for — a `pump` that
/// *waits on another client* is not late by a scheduling quantum, it is late by
/// the whole conversation: the backend's own two-second selection deadline, or
/// the hundreds of round trips an `INCR` transfer takes.
///
/// The load-independent statement of the same property is the pump **count** —
/// see [`Session::pumps`] — and where a test can make that statement it does,
/// because a blocking implementation completes the transfer in one `pump` at
/// any load and no clock is involved in noticing.
pub(super) const SLOWEST_PUMP: Duration = Duration::from_millis(1_500);

/// The screen `run-x11-e2e.sh` asks Xvfb for.
pub(super) const SCREEN: PhysicalSize = PhysicalSize::new(1920, 1080);

/// A shell, a peer client, and the events the shell has produced.
pub(super) struct Session {
    pub(super) shell: Box<dyn Shell>,
    pub(super) peer: Peer,
    pub(super) events: Vec<ShellEvent>,
    /// Every window this session opened, so [`Drop`] can withdraw them.
    ///
    /// [`window`](Self::window) fills it; a test that calls `create_window`
    /// directly has to push its handle here itself, and one that does not is
    /// a flake in the *next* test rather than a tidiness lapse.
    ///
    /// **A process that exits with a window still mapped is not what a game
    /// does**, and `openbox` does not survive thirty of them: the connection
    /// closing destroys the windows underneath it, and the manager was left
    /// with `_NET_ACTIVE_WINDOW` naming an XID no longer in
    /// `_NET_CLIENT_LIST`. From that point it focuses nothing new, so every
    /// focus-needing test for the rest of the run times out — which is exactly
    /// the tail of failures this suite had, and why each of them passed alone.
    ///
    /// # And the next test pays for it, because XIDs are reused
    ///
    /// The second failure is worse, because it lands on a *different* test.
    /// Each test is its own process and the server hands a fresh client the
    /// resource base the last one released, so every session's first window is
    /// the same XID. A process that exits without withdrawing leaves `openbox`
    /// still holding the `MapRequest` for a window that is now destroyed; it
    /// manages it anyway — `openbox` 3.6.1's `client_get_area` reads the result
    /// of a `XGetWindowAttributes` it never checked, so the client it registers
    /// has uninitialised dimensions and no `WM_CLASS`, which is how its own
    /// debug log names the case — and that dead client keeps the XID. The
    /// next process creates its window, gets the same XID, and its
    /// `MapRequest` is routed to the manager's *client* handler, whose whole
    /// body is `if (!client->iconic) break;`. Nothing happens. The window is
    /// never framed, and the next test that waits for placement waits out its
    /// deadline.
    ///
    /// Withdrawing first is what closes it: `openbox`'s `window_manage` checks
    /// its own queue for an unmap or destroy of the window it is about to
    /// manage, and refuses when it finds one.
    pub(super) windows: Vec<WindowId>,
    /// The longest any single [`pump`](Self::pump) has taken.
    ///
    /// `Shell::pump` promises to be finite and non-blocking, and the clipboard
    /// is the first thing in this backend that could break that promise — it
    /// waits on another client answering over the same socket. Recording it
    /// here means every test that pastes is also a test that the frame loop
    /// kept running.
    pub(super) slowest_pump: Duration,
    /// How many times [`pump`](Self::pump) has been called.
    ///
    /// The load-independent half of the same question. A backend that answered
    /// a 334-chunk `INCR` transfer by blocking would finish it inside a single
    /// `pump`; one that alternates with the peer, as the seam requires, cannot
    /// take fewer turns than there are chunks. Counting the turns states that
    /// without consulting a clock, so it means the same thing on an idle
    /// machine and on a runner with nothing left to give.
    pub(super) pumps: u32,
}

/// How many agreeing reads of a window's origin count as "the manager has
/// finished placing it".
///
/// A settling count rather than a signal, because X11 offers no "placement is
/// done" event: a reparenting manager moves the frame after it reparents, and
/// the only thing a second client can observe is the origin it reports. Each
/// read is separated by a `pump` and its event wait, so this is a poll with a
/// deadline rather than a sleep — [`Session::pump_until`] still fails loudly if
/// the origin never settles.
const ORIGIN_SETTLED_POLLS: u32 = 3;

impl Session {
    pub(super) fn open() -> Self {
        let expect_wm = std::env::var("CRCBL_E2E_EXPECT_WM").is_ok();
        let deadline = Instant::now() + WAIT;
        let shell = loop {
            let shell = crcbl_shell::open_backend(ShellBackend::X11)
                .expect("the harness exported DISPLAY for a live Xvfb");
            if !expect_wm || shell.caps().contains(ShellCaps::SERVER_DECORATIONS) {
                break shell;
            }
            // A window manager takes `_NET_SUPPORTING_WM_CHECK` some time after
            // it starts, and capabilities are latched per connection — so the
            // only way to wait for one is to open again. A deadline and a poll,
            // never a sleep.
            assert!(
                Instant::now() < deadline,
                "CRCBL_E2E_X11_WM was set but no window manager claimed the display"
            );
            drop(shell);
            std::thread::sleep(Duration::from_millis(50));
        };
        assert_eq!(shell.backend(), ShellBackend::X11);
        let mut session = Self {
            shell,
            peer: Peer::new().expect("libxcb-xtest and a second connection"),
            events: Vec::new(),
            windows: Vec::new(),
            slowest_pump: Duration::ZERO,
            pumps: 0,
        };
        // **The pointer is the one piece of state every test in this suite
        // shares.** Each runs in its own process against one X server, and
        // `XTEST` leaves the pointer wherever the last test put it — so a test
        // that warped it to `(500, 500)` decides where the *next* test's window
        // is placed, whether that window is under the pointer when it maps, and
        // therefore what `openbox` does about focus. That is how this suite came
        // to have a tail of tests that passed alone and failed in a full run,
        // and which tests were in the tail moved whenever anything was
        // reordered.
        //
        // Parking it at the centre makes each test start from the same display,
        // whatever ran before. The screen is the harness's, so the centre is a
        // point that exists.
        session.peer.motion(
            i16::try_from(SCREEN.width / 2).expect("half a screen fits in an i16"),
            i16::try_from(SCREEN.height / 2).expect("half a screen fits in an i16"),
        );
        if expect_wm {
            session.wait_for_a_managing_window_manager(deadline);
        }
        session
    }

    /// Waits until the window manager manages windows, not merely until it
    /// has claimed the display.
    ///
    /// **`openbox` sets `_NET_SUPPORTING_WM_CHECK` before it redirects
    /// maps**, and on a loaded CI runner the gap is long enough to land a
    /// test's first window in: mapped straight onto the root, never managed,
    /// and absent from `_NET_CLIENT_LIST` for good (seen on 2026-10-23, run
    /// 39855784676, by the first test that needed management). So a probe is
    /// mapped and the manager must list it; one mapped in the gap is
    /// withdrawn and another tried.
    fn wait_for_a_managing_window_manager(&mut self, deadline: Instant) {
        let root = self.peer.root();
        let listed = |peer: &mut Peer, xid: u32| {
            peer.window_property(root, "_NET_CLIENT_LIST")
                .unwrap_or_default()
                .as_chunks::<4>()
                .0
                .iter()
                .any(|word| u32::from_ne_bytes(*word) == xid)
        };
        loop {
            assert!(
                Instant::now() < deadline,
                "the window manager claimed the display but never managed a window"
            );
            let probe = self
                .shell
                .create_window(&desc("window manager probe"))
                .expect("create the probe");
            let xid = self.xid(probe);
            let tried = Instant::now() + Duration::from_secs(1);
            let mut managed = false;
            while Instant::now() < tried && !managed {
                self.pump();
                managed = listed(&mut self.peer, xid);
                self.shell.wait_events(Some(Duration::from_millis(10)));
            }
            let _ = self.shell.set_visible(probe, false);
            let _ = self.shell.destroy_window(probe);
            // Delivers the probe's `WindowDestroyed`, so it is cleared below
            // rather than handed to the test as its own.
            self.pump();
            while listed(&mut self.peer, xid) && Instant::now() < deadline {
                self.pump();
                self.shell.wait_events(Some(Duration::from_millis(10)));
            }
            self.events.clear();
            if managed {
                return;
            }
        }
    }

    /// A point inside `window`, given in coordinates relative to its top-left.
    ///
    /// See [`Peer::window_origin`] for why a test cannot simply name a screen
    /// coordinate: a managed window is not at the origin.
    ///
    /// **Under a window manager this first waits for the window to be placed.**
    /// `openbox` reparents asynchronously, and until it has, the origin reads
    /// `(0, 0)` — the same answer an unmanaged window gives — so the point
    /// computed here would be window-relative while the backend, reading the
    /// origin a moment later, translates against the real one. That mismatch
    /// surfaces as a pointer position off by the whole window origin, in a
    /// test that is not about placement at all. `Peer::window_parent` is what
    /// tells the two states apart: a placed window is inside the frame, not
    /// under the root.
    pub(super) fn point_in(&mut self, window: WindowId, x: i16, y: i16) -> (i16, i16) {
        let xid = self.xid(window);
        if self.has_window_manager() {
            let root = self.peer.root();
            self.pump_until_reporting(
                "the window manager to place the window",
                |session| {
                    session
                        .peer
                        .window_parent(xid)
                        .is_some_and(|parent| parent != root)
                },
                // What the predicate was reading, because the two states it
                // can end in are different bugs: a parent that is still the
                // root means the window manager never managed *this* window,
                // and a `None` means the window was not there to ask about.
                //
                // The first is what this wait failed with, at about one CI run
                // in four, until every test was made to withdraw its window
                // before its process exits — see [`Session::windows`] for the
                // mechanism. A recurrence starts there.
                |session| {
                    format!(
                        "; window {xid:#x}, parent {:x?}, root {root:#x}, origin {:?}",
                        session.peer.window_parent(xid),
                        session.peer.window_origin(xid),
                    )
                },
            );
            // **Reparenting is not placement, and the gap between them is what
            // made this flake.** `openbox` puts the client inside a frame and
            // moves the frame *afterwards*, so an origin read the instant the
            // parent stops being the root can still be the pre-placement
            // `(0, 0)`. The point computed from it is then window-relative
            // while the backend, translating a moment later, uses the real
            // origin — and the drop arrives at minus the whole window origin.
            // Measured at 2 failures in 60 runs under `openbox` and twelve
            // spinners before this wait, and the CI leg failed the same way.
            //
            // So wait for the origin to hold still rather than for the parent
            // to change: `ORIGIN_SETTLED_POLLS` agreeing reads, each after a
            // `pump` and its event wait, which is a poll with a deadline
            // rather than a sleep.
            let mut last = None;
            let mut agreed = 0_u32;
            self.pump_until("the window's origin to stop moving", |session| {
                let now = session.peer.window_origin(xid);
                if now.is_some() && now == last {
                    agreed += 1;
                } else {
                    agreed = 0;
                }
                last = now;
                agreed >= ORIGIN_SETTLED_POLLS
            });
        }
        let (origin_x, origin_y) = self
            .peer
            .window_origin(xid)
            .expect("the window is still alive");
        (origin_x + x, origin_y + y)
    }

    /// Whether a window manager was running when the shell connected.
    pub(super) fn has_window_manager(&self) -> bool {
        self.shell.caps().contains(ShellCaps::SERVER_DECORATIONS)
    }

    /// One turn of the loop: the peer, then the shell.
    ///
    /// Both in one thread and in this order, which is the shape the X11
    /// clipboard's self-selection deadlock is avoided by — see the
    /// `x11_test_support` module docs.
    pub(super) fn pump(&mut self) {
        self.peer.service();
        let started = Instant::now();
        let events = &mut self.events;
        self.shell.pump(&mut |event| events.push(event));
        self.slowest_pump = self.slowest_pump.max(started.elapsed());
        self.pumps += 1;
    }

    /// Pumps until `ready`, or fails naming what never happened.
    ///
    /// A deadline and a poll, never a fixed sleep: `docs/process.md`
    /// makes that the rule for anything asynchronous, and another X client
    /// answering is the asynchronous case the rule was written for.
    ///
    /// `ready` takes `&mut Session` because some of what has to be waited for
    /// is only observable by *asking the peer* — reading a property off the
    /// server needs an interned atom, and interning caches. A probe that could
    /// only read state the shell had already delivered would push those tests
    /// back onto a fixed pump, which is the trap this exists to close.
    pub(super) fn pump_until(&mut self, what: &str, ready: impl FnMut(&mut Self) -> bool) {
        self.pump_until_reporting(what, ready, |_| String::new());
    }

    /// [`pump_until`](Self::pump_until), with a description of the state the
    /// predicate was reading added to the failure.
    ///
    /// **The bare form can only say what did not happen, which is the half a
    /// reader already knows.** A wait that times out in CI and nowhere else is
    /// exactly the one nobody can attach a debugger to, so what it prints is
    /// the whole of the evidence: `report` runs once, at the deadline, and puts
    /// the values the predicate was looking at into the panic. It is not run on
    /// the happy path, so it may cost whatever a diagnosis costs.
    pub(super) fn pump_until_reporting(
        &mut self,
        what: &str,
        mut ready: impl FnMut(&mut Self) -> bool,
        report: impl FnOnce(&mut Self) -> String,
    ) {
        let deadline = Instant::now() + WAIT;
        loop {
            self.pump();
            if ready(self) {
                return;
            }
            // **A dead connection is reported as itself, not as a timeout.**
            // Every `Peer` query answers `None` once the connection is gone, so
            // a predicate polling one would sit here for the whole deadline and
            // then name `what` as the thing that never happened — a diagnosis
            // that sends the next reader after the wrong bug. This is the
            // difference between "the window manager was slow" and "there was
            // nothing left to ask".
            if let Some(code) = self.peer.connection_error() {
                panic!(
                    "the X connection failed (xcb error {code}) while waiting for {what}; \
                     events so far: {:?}",
                    self.names()
                );
            }
            if Instant::now() >= deadline {
                let names = self.names();
                let detail = report(self);
                panic!(
                    "timed out after {WAIT:?} waiting for {what}; events so far: {names:?}{detail}"
                );
            }
            // Also exercises `ShellCaps::EVENT_WAIT`: a backend that claims it
            // and does not block would spin this loop, and one that blocks
            // forever would never reach the deadline check.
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

    /// Pumps until the display has stopped producing events.
    ///
    /// **A window manager keeps talking after the window is on screen**, and
    /// none of it is the test's doing: `openbox` reparents, configures the
    /// frame, focuses the new window and writes half a dozen properties, and
    /// the last of those lands well after `MapNotify`. A test that started
    /// measuring at the map counts that housekeeping as its own result — which
    /// is how "one resize, one `Resized`" came to see two.
    ///
    /// There is no event that says "the manager has finished", so quiet is the
    /// only available definition: [`QUIET_TURNS`] consecutive pumps that
    /// produce nothing. Bounded by the same deadline as everything else, and it
    /// fails rather than returning when the display never goes quiet — a
    /// display that never stops talking is a finding, not something to wait out.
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
                "the display never went quiet; events so far: {:?}",
                self.names()
            );
            self.shell.wait_events(Some(Duration::from_millis(10)));
        }
    }

    /// Creates a window and waits for the first configuration.
    ///
    /// The mandatory create-then-wait loop, in one place because every test
    /// needs it. On X11 it completes on the first pump — the server knew the
    /// size before `create_window` returned — which is exactly what
    /// [`a_window_has_no_size_until_it_is_pumped`] asserts separately.
    pub(super) fn window(&mut self, desc: &WindowDesc<'_>) -> WindowId {
        let window = self.shell.create_window(desc).expect("create_window");
        self.windows.push(window);
        self.pump_until("the first configuration", |session| {
            session
                .shell
                .window_state(window)
                .is_ok_and(|state| state.is_configured())
        });
        // **With a window manager, a configured window is not yet a settled
        // one.** The manager reparents it into a frame and configures it again,
        // and both of those land *before* `MapNotify` — so a test that started
        // asserting at the first configure would see the manager's own
        // housekeeping mixed into whatever it went on to do, and "one resize,
        // one event" would count two. Waiting for the map is waiting for the
        // manager to have finished.
        //
        // Only when one is running, and only when the window was asked to be
        // visible: with no window manager the first configure really is the
        // whole story, which is what `a_window_has_no_size_until_it_is_pumped`
        // pins down separately.
        if desc.visible && self.has_window_manager() {
            self.pump_until("the window manager to map the window", |session| {
                session
                    .shell
                    .window_state(window)
                    .is_ok_and(|state| state.visible)
            });
            self.settle();
        }
        window
    }

    /// The window's XID, which is what the peer has to name it by.
    pub(super) fn xid(&self, window: WindowId) -> u32 {
        match self.shell.surface_target(window).expect("surface target") {
            SurfaceTarget::Xcb { window, .. } => window,
            other => panic!(
                "the X11 backend produced a {} target",
                other.platform_name()
            ),
        }
    }

    /// Gives a window keyboard focus and waits for the shell to agree.
    ///
    /// With no window manager nothing else ever sets the input focus, so
    /// without this every keyboard test would assert against events that were
    /// delivered to the root window instead.
    ///
    /// # Asked once per turn, not once
    ///
    /// `SetInputFocus` on a window that is not **viewable** is a `BadMatch`,
    /// and the peer's request is unchecked — so a focus asked for too early is
    /// dropped in silence and nothing ever asks again. Bare `Xvfb` never showed
    /// it: a window there is viewable the moment it is mapped. Under a
    /// reparenting window manager it is not viewable until the manager has
    /// mapped its frame, and `window` above returns as soon as the first
    /// `ConfigureNotify` arrives — which on X11 is *before* `MapNotify`. So the
    /// call usually landed in that gap, and which tests it hit changed from run
    /// to run.
    ///
    /// Retrying inside the poll costs one request per turn against `Xvfb`,
    /// where the first one has already worked.
    ///
    /// # Which request depends on whether a window manager is running
    ///
    /// **A window manager owns the input focus**, and a client that sets it
    /// behind the manager's back is not overruling it — it is starting a fight.
    /// `openbox` watches `FocusIn` and puts the focus back where its own policy
    /// says it belongs, so `SetInputFocus` in a loop ping-pongs: the peer wins
    /// some turns, `openbox` wins others, and which of them holds it when the
    /// deadline expires changed from run to run. That is what made five of this
    /// suite's tests fail in a full pass and pass on their own.
    ///
    /// EWMH's `_NET_ACTIVE_WINDOW` client message is the request a pager or a
    /// taskbar makes, and it *asks the window manager* to focus the window
    /// instead of going around it — so there is nothing to fight. Source
    /// indication `2` means "a pager", which is the value that asks a manager
    /// to bypass its focus-stealing prevention; `1` (an application) is the one
    /// a manager is entitled to refuse.
    pub(super) fn focus(&mut self, window: WindowId) {
        let xid = self.xid(window);
        let managed = self.has_window_manager();
        // The pointer has to be over the frame for the click below to land on
        // it, and parking it there once is also what stops `openbox` taking the
        // focus away again: it decides focus from where the pointer is when a
        // window maps, and the previous test left it wherever it liked.
        self.pump_until("keyboard focus", |session| {
            let mapped = session
                .shell
                .window_state(window)
                .is_ok_and(|state| state.visible);
            if !managed {
                // Nothing else ever will — see above.
                session.peer.focus(xid);
            } else if mapped {
                // Only once the window is mapped: `_NET_ACTIVE_WINDOW` names a
                // window the manager is managing, and one sent before the map
                // request has been processed is addressed to a window `openbox`
                // has never heard of.
                session.peer.activate(xid);
            }
            session
                .shell
                .window_state(window)
                .is_ok_and(|state| state.focused)
        });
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
    /// Withdraws and destroys everything this session opened.
    ///
    /// See [`Session::windows`] for what a window manager does with a client
    /// that just disappears. `set_visible(false)` is the ICCCM withdrawal —
    /// the backend follows it with the synthetic `UnmapNotify` the spec asks
    /// for — and `destroy_window` is the rest of it; a few pumps give the
    /// manager the events before the connection goes.
    ///
    /// Failures are ignored on purpose: a test that already destroyed its
    /// window, or one panicking its way out with a stale handle, must not turn
    /// a real assertion failure into a confusing second panic while unwinding.
    fn drop(&mut self) {
        let mut xids = Vec::new();
        for window in core::mem::take(&mut self.windows) {
            if let Ok(SurfaceTarget::Xcb { window: xid, .. }) = self.shell.surface_target(window) {
                xids.push(xid);
            }
            let _ = self.shell.set_visible(window, false);
            let _ = self.shell.destroy_window(window);
        }
        if xids.is_empty() || !self.has_window_manager() {
            return;
        }
        // Wait for the manager to have *acted* on the withdrawal, not merely to
        // have been told: `_NET_CLIENT_LIST` losing the window is the manager
        // saying it has stopped managing it. A fixed number of pumps would be
        // a sleep by another name, and the whole point is that the next test's
        // process starts against a manager that has finished with this one.
        let deadline = Instant::now() + WAIT;
        let root = self.peer.root();
        loop {
            self.shell.pump(&mut |_| {});
            let listed = self
                .peer
                .window_property(root, "_NET_CLIENT_LIST")
                .unwrap_or_default();
            let still_there =
                xids.iter().any(|xid| {
                    listed.as_chunks::<4>().0.iter().any(|word| {
                        u32::from_ne_bytes([word[0], word[1], word[2], word[3]]) == *xid
                    })
                });
            if !still_there || Instant::now() >= deadline {
                return;
            }
        }
    }
}

pub(super) fn desc<'a>(title: &'a str) -> WindowDesc<'a> {
    WindowDesc {
        title,
        app_id: "sh.kryptic.crcbl.e2e",
        size: LogicalSize::new(640.0, 480.0),
        ..WindowDesc::default()
    }
}
