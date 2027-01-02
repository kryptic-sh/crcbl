//! The window the session shares, AppKit's account of it, and the activation.

use std::time::{
    Duration,
    Instant,
};

use crcbl_core::log::Filter;
use crcbl_shell::{
    LogicalSize,
    PhysicalSize,
    Shell,
    ShellEvent,
    session_support,
};

use super::frontmost;

/// The window's title, which is **how this session finds its own window**.
///
/// [`session_support::window_facts`] looks it up by this among
/// `-[NSApp windows]`, so it is the identity every readback rests on rather
/// than a decoration — and the same string is what tells
/// [`session_support::key_window`]'s answer apart from another
/// application's.
pub(super) const TITLE: &str = "crcbl appkit session";

/// How long any one step may take before the session is called stuck.
///
/// A window system that answers at all answers in milliseconds; this is
/// long enough that a loaded runner is not mistaken for a broken one, and
/// short enough that a genuine hang is a failure rather than a timeout of
/// the job.
pub(super) const DEADLINE: Duration = Duration::from_secs(10);

/// The size asked for. Deliberately small: the Windows runner's desktop
/// turned out to be 1024×768, and a window that does not fit is one the
/// system is entitled to move or resize before anyone looks at it.
pub(super) const REQUESTED: LogicalSize = LogicalSize::new(640.0, 480.0);

// -----------------------------------------------------------------------
// M4: AppKit as the judge
// -----------------------------------------------------------------------

/// Puts a logger behind the backend's own `log::` calls.
///
/// # Instrumentation that cannot report is the same defect as a check that cannot fail
///
/// `appkit::window::mode::set_frame` reads the frame back after every placement
/// and warns when the window did not go where it was put — and that warning
/// was added, shipped, and **produced nothing**, because nothing in this
/// process had ever installed a logger. `crcbl_core::log::warn!` with no logger behind it
/// is a discarded string. A whole CI round trip was spent on a diagnostic
/// that was structurally incapable of speaking, which is exactly the shape
/// this suite keeps finding in assertions and had not thought to look for in
/// logging.
///
/// # The filter is fixed here rather than read from the environment
///
/// `Filter::from_env` would leave the session's own diagnosis depending on
/// whether a CI job happened to set `CRCBL_LOG`, and the job does not. The
/// backend's window and shell modules are turned up to `debug` and
/// everything else left at `info`, so the placement trail is complete and
/// nothing else buries it — `shell` is where `set_mode` brackets what
/// `window` reports, and it contains no other `debug!` at all, so widening
/// to it costs exactly one line of output. `try_init_logging` rather than
/// `init_logging` because its `Result` says whether a logger was already
/// installed, and ignoring that silently is how this went wrong the first
/// time.
pub(super) fn install_logger() {
    let filter =
        Filter::parse("info,crcbl_shell::appkit::window=debug,crcbl_shell::appkit::shell=debug");
    match crcbl_core::log::try_init_logging(filter) {
        Ok(()) => println!(
            "crcbl appkit session: logging installed — backend warnings and the window \
             module's placement trail follow on stderr"
        ),
        Err(error) => println!(
            "crcbl appkit session: a logger was already installed, so the backend's own \
             account of where it put the window may be filtered out: {error}"
        ),
    }
}

/// Everything AppKit will say about **this session's own window**, or a
/// failure naming the step that asked.
///
/// The window is found by [`TITLE`] among `-[NSApp windows]`, so this is
/// also the check that the window is still ours and still named: a title
/// that changed is a lookup that fails, carrying every title that was there
/// instead. That is what replaced an `assert_eq!` on the title, which could
/// only have been made about a window already found by some other means.
pub(super) fn appkit_says(step: &str) -> session_support::WindowFacts {
    session_support::window_facts(TITLE).unwrap_or_else(|detail| {
        panic!(
            "crcbl appkit session: {step}: {detail}\n\
             What the application says: {:?}",
            session_support::activation(TITLE)
        )
    })
}

/// Tries to make this process frontmost and its window key, and answers what
/// AppKit said once it stopped trying.
///
/// # Judged by the mechanism, not by a return value
///
/// [`frontmost::ask`] answering `true` means a method returned `YES`, which
/// is not the same as the session having activated anything. What is read
/// instead is [`session_support::activation`], which is `-[NSApp isActive]`
/// and `-[NSWindow isKeyWindow]` — the two things that decide where an
/// injected event actually lands. That is the same standard
/// `tests/win32_e2e.rs` holds `take_foreground` to, which judges by
/// `GetForegroundWindow` and ignores what `SetForegroundWindow` returned.
///
/// The lever is pulled once per turn rather than once, for the reason that
/// suite gives too: a single refusal must not decide a test.
///
/// `Ok` when both are true, `Err` carrying the last state otherwise —
/// **which is not a failure**, only the fact that injection cannot proceed.
/// See [`injection_skipped`].
pub(super) fn take_activation(
    shell: &mut Box<dyn Shell>,
) -> Result<session_support::Activation, session_support::Activation> {
    let started = Instant::now();
    let mut announced = false;
    loop {
        let asked = frontmost::ask();
        if !announced {
            announced = true;
            // Printed once, and it is the line that separates "the lever
            // does not exist on this system" from "the lever said yes and
            // the session did nothing" — two findings a bare timeout could
            // not tell apart.
            println!(
                "crcbl appkit session: asked the session for activation; \
                 -[NSRunningApplication activateWithOptions:] answered {asked}"
            );
        }
        shell.pump(&mut |_event: ShellEvent| {});
        let state = session_support::activation(TITLE).unwrap_or_else(|detail| {
            panic!(
                "crcbl appkit session: the shell is open and there is no NSApplication \
                 behind it: {detail}"
            )
        });
        // Both halves: an active application whose key window belongs to
        // somebody else sends this session's keystrokes to that window, and
        // a key window in an inactive application receives nothing at all.
        if state.app_active && state.is_key {
            return Ok(state);
        }
        if started.elapsed() >= DEADLINE {
            return Err(state);
        }
        shell.wait_events(Some(Duration::from_millis(20)));
    }
}

/// Says — at length, and where nobody can miss it — that the injected-input
/// half of this session did not run, and why.
///
/// # A skip that is quiet is worse than a failure
///
/// `docs/process.md` names a silently-skipped end-to-end check as a
/// known trap: it reports the same green as one that ran, so a path stops
/// being covered and nothing says so. This is the opposite of that. It names
/// what was skipped, names what is therefore unverified, and prints the
/// [`session_support::Activation`] evidence inline so the next reader can
/// tell the session's refusal from a defect of ours without another CI round
/// trip.
///
/// It does **not** fail the session, and that is deliberate: whether a CI
/// runner activates an unbundled binary is not a property of this engine,
/// and a red run here would say the backend is broken when it is not.
pub(super) fn injection_skipped(refused: &session_support::Activation) {
    // Which of the two refused, read off the evidence rather than assumed:
    // the observed case is an inactive application, and an active one whose
    // keyboard is elsewhere is a different sentence with the same
    // consequence.
    let mechanism = if refused.app_active {
        "the application is active but the keyboard is on another window"
    } else {
        "the application never became active"
    };
    // The half that says whose defect this is, and it is a genuine branch:
    // `can_become_key: false` on a `CrcblWindow` would be **ours** — the
    // `canBecomeKeyWindow` override missing from the class the window turned
    // out to be, which is a borderless window that silently stops taking
    // keystrokes. A CI run must not have to know which one it got.
    let whose = if refused.can_become_key {
        "can_become_key is true, so the CrcblWindow canBecomeKeyWindow override is installed \
         and answering: this is the session refusing to activate an unbundled binary, and no \
         backend can fix it"
    } else {
        "can_become_key is FALSE on our own window, which is a defect of this backend and not \
         the runner's refusal: the canBecomeKeyWindow override is not on the class the window \
         turned out to be, and a borderless window would silently stop receiving keystrokes"
    };
    println!(
        "crcbl appkit session: ============================================================\n\
         crcbl appkit session: INJECTED INPUT WAS NOT EXERCISED — {mechanism}, so no window \
         of this process holds it.\n\
         crcbl appkit session: CGEventPost puts an event in the *session's* stream and the \
         session gives it to whatever is frontmost, so posting now would type this test's \
         keystrokes into some other process on the runner rather than into our window.\n\
         crcbl appkit session: What AppKit says: {refused:?}\n\
         crcbl appkit session: {whose}. The harness asked for activation itself, once per \
         turn for {DEADLINE:?}, through -[NSRunningApplication activateWithOptions:] and \
         -[NSApp activateIgnoringOtherApps:], and was refused.\n\
         crcbl appkit session: SKIPPED: the injected key and its release, the TextCommit \
         behind interpretKeyEvents:, the arrow key, the window-server pointer motion, the \
         click, the wheel notch, and the warp round trip — which is skipped because \
         reading a warp back needs a posted mouse-moved, a warp generating no event of \
         its own. Nothing else: the capability set, the confine refusal, the pointer \
         modes, the cursors, the clipboard, pbcopy/pbpaste, the resize, both mode flips \
         and every AppKit readback all ran and asserted.\n\
         crcbl appkit session: STILL UNVERIFIED ON CI: interpretKeyEvents: and the whole \
         injected-input path. docs/backlog.md carries it as a gap, on the same terms as \
         the F11 pass that needs a renderer.\n\
         crcbl appkit session: ============================================================"
    );
}

/// What `NSWindow` says about the window the shell just built.
///
/// # Three structural claims stop being structural here
///
/// `appkit::view`'s module docs list five switches that decide whether an
/// event is *generated or routed*, and all five were carried as "structural
/// rather than verified" since M2 — because each is invisible to a test
/// that calls the responder method itself. Three of them have a readback on
/// a live window, and this is where they are read:
///
/// * **`setAcceptsMouseMovedEvents:`** — the system generates no
///   `NSEventTypeMouseMoved` at all for a window that answers `false`, so a
///   game would have a pointer that only moves while a button is held.
/// * **`makeFirstResponder:`** — `sendEvent:` delivers key events to the
///   first responder, which is the *window* until something claims it. A
///   window that is its own first responder swallows every keystroke.
/// * **`registerForDraggedTypes:`** — on the real window this time, rather
///   than on the throwaway view
///   [`session_support::dragged_types_register_on_a_view`] builds, so it also
///   says that a window carrying a tracking area and a first responder still
///   ends up registered.
///
/// # None of it needs the window to be key, and M4 learned that the hard way
///
/// The first version reached the window through `-[NSApp keyWindow]` and
/// waited for one, so on a runner that never activates this whole function
/// — the three switches included — never ran at all. Every field it reads is
/// an accessor any `NSWindow` answers whether or not it has the keyboard, so
/// it now reads them off this session's own window, found by title. Whether
/// the window *is* key is reported by [`session_support::WindowFacts`] and
/// gates only the injection.
pub(super) fn appkit_agrees(size: PhysicalSize) -> session_support::WindowFacts {
    let facts = appkit_says("the window AppKit knows about");
    assert!(
        facts.accepts_mouse_moved,
        "-[NSWindow acceptsMouseMovedEvents] is what makes pointer motion exist at all; \
         without it a game's camera only moves while a button is held: {facts:?}"
    );
    assert_eq!(
        facts.first_responder, "CrcblView",
        "the content view has the first responder, so `sendEvent:` routes key events to it \
         rather than to the window: {facts:?}"
    );
    assert_eq!(
        facts.content_view, "CrcblView",
        "and the content view is this backend's own class: {facts:?}"
    );
    assert_eq!(
        facts.dragged_types,
        vec!["public.file-url".to_owned()],
        "a window created with accept_drops: true is registered for exactly the type this \
         backend reads; AppKit sends no dragging message to a view registered for nothing: \
         {facts:?}"
    );
    assert!(facts.titled, "a windowed window is titled: {facts:?}");

    // The extent, judged the long way round: the content view's frame in
    // points times the window's backing scale. The backend computes the same
    // number through `convertRectToBacking:` on the view's *bounds*, so this
    // is two different AppKit reads agreeing rather than the backend agreeing
    // with itself.
    assert_eq!(
        (
            (facts.content_points[0] * facts.backing_scale).round() as u32,
            (facts.content_points[1] * facts.backing_scale).round() as u32,
        ),
        (size.width, size.height),
        "the seam reported {size:?}; AppKit says the content view is {:?} points at a \
         backing scale of {}",
        facts.content_points,
        facts.backing_scale
    );
    println!(
        "crcbl appkit session: AppKit agrees — first responder {}, mouse-moved {}, dragged \
         types {:?}, scale {}, application active {}, window key {}",
        facts.first_responder,
        facts.accepts_mouse_moved,
        facts.dragged_types,
        facts.backing_scale,
        facts.app_active,
        facts.is_key
    );
    facts
}

/// Pumps until `ready` answers, or fails naming the step that did not.
pub(super) fn wait_for<T>(
    shell: &mut Box<dyn Shell>,
    what: &str,
    mut ready: impl FnMut(&mut Box<dyn Shell>) -> Option<T>,
) -> T {
    let started = Instant::now();
    let mut seen = Vec::new();
    loop {
        shell.pump(&mut |event: ShellEvent| seen.push(event.name()));
        if let Some(value) = ready(shell) {
            return value;
        }
        assert!(
            started.elapsed() < DEADLINE,
            "crcbl appkit session: waited {DEADLINE:?} for {what} and it never came; \
             the events that did arrive were {seen:?}"
        );
        // Sleeping is what `wait_events` is for, and exercising it here is
        // free: it is advisory, so a backend that returns immediately just
        // spins this loop as it would have anyway.
        shell.wait_events(Some(Duration::from_millis(20)));
    }
}
