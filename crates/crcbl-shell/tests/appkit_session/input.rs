//! Pointer modes, cursors, the input method and injected input.

use std::time::{
    Duration,
    Instant,
};

use crcbl_shell::{
    ButtonState,
    CursorIcon,
    KeyCode,
    Keysym,
    PhysicalPoint,
    PhysicalRect,
    PhysicalSize,
    PointerButton,
    PointerMode,
    ScrollDelta,
    Shell,
    ShellCaps,
    ShellEvent,
    TextPurpose,
    WindowId,
    session_support,
};

use super::harness::{
    DEADLINE,
    TITLE,
    appkit_says,
};
use super::quartz;

/// `kVK_ANSI_A`, which `appkit::keys::key_code` maps to
/// [`KeyCode::KeyA`] — and which, unlike an arrow key, is a character.
const VK_A: u16 = 0x00;

/// `kVK_UpArrow`. A key that moves a cursor and commits no text, which is
/// the other half of the text assertion.
const VK_UP_ARROW: u16 = 0x7E;

/// The relative delta the injected pointer move carries, in Quartz's global
/// display coordinates — **right and up**, since Quartz's Y is down.
///
/// It is both the distance the cursor travels and the value written into
/// the event's `kCGMouseEventDeltaX`/`Y`, so the two cannot drift apart.
///
/// Every part of the pair is doing a job:
///
/// * **The magnitudes differ**, so a backend reading `deltaX` and `deltaY`
///   out of each other's field reports a pair that is wrong rather than one
///   that happens to be symmetric.
/// * **The signs differ**, so the reflection this whole check exists for
///   fails *distinctly* from a swap: reflecting Y makes the second
///   component positive, while swapping makes the first one negative.
///   Having a negative component at all is also the only way to see that one
///   survives the trip rather than being clamped or `abs`ed somewhere.
/// * **It is large enough to be identifiable.** `wait_for_pointer` posts
///   moves at the parked point, so this move's report has to be
///   recognisable as this one and not as one of those; half of each
///   component is the margin that decides it.
/// * **It is small enough to stay on the window**, since a mouse-moved
///   event goes to whatever is under the cursor, and the parked point is a
///   quarter of the way in from the window's top-left corner.
const NUDGE: (i64, i64) = (40, -30);

/// How far a reported pointer position may sit from the one that was asked
/// for and still be a report *of* it.
///
/// One backing pixel per space crossed: a warp lands on a whole display
/// pixel and the report comes back through the view's points, so the two
/// need not agree exactly. It is also what makes a position *identifying* —
/// [`wait_for_pointer`] uses it to tell its own report from somebody
/// else's, so it has to stay far smaller than the distance between the
/// points this session parks the cursor at.
const POINTER_SLACK: f64 = 3.0;

/// The M2 half: the capability set, the pointer modes and the cursor.
///
/// **Nothing here posts an event**, which is what keeps it on this side of
/// the activation gate. Every assertion is either a property of the
/// capability set or a call whose contract is that it fails only for a stale
/// handle, so all of it runs on a runner that never activates. The half that
/// needs the window server to answer is [`warp_round_trip`].
pub(super) fn input(shell: &mut Box<dyn Shell>, window: WindowId, size: PhysicalSize) {
    let caps = shell.caps();
    assert!(
        caps.has_mouselook(),
        "a locked pointer and a delta beside it are both implemented: {caps:?}"
    );
    assert!(caps.contains(ShellCaps::POINTER_WARP), "{caps:?}");
    assert!(caps.contains(ShellCaps::TEXT_COMPOSE), "{caps:?}");
    assert!(
        caps.contains(ShellCaps::CURSOR_SHAPE),
        "NSCursor applies every shape: {caps:?}"
    );
    assert!(
        caps.contains(ShellCaps::TEXT_IME),
        "fields switch the input method, the pre-edit is sent and the candidate window \
         follows the caret: {caps:?}"
    );
    assert!(
        !caps.contains(ShellCaps::POINTER_CONFINE),
        "macOS has no confine API and this backend must not claim one: {caps:?}"
    );

    // The capability and the method agree, which is what makes the bit
    // checkable rather than decorative.
    let refused = shell
        .set_pointer_mode(window, PointerMode::Confined)
        .expect_err("confinement is not implementable on this platform");
    assert!(
        refused.to_string().contains("confine"),
        "the refusal has to name the mode, or nobody can act on it: {refused}"
    );

    // A warp to somewhere outside the window is **clamped, not refused** —
    // a seam claim that needs nobody to be listening, so it stays here.
    // Past the bottom-right corner, so the system's clamp to the display
    // arrangement lands it in the screen's corner.
    shell
        .warp_pointer(
            window,
            PhysicalPoint::new(
                f64::from(size.width) + 200.0,
                f64::from(size.height) + 200.0,
            ),
        )
        .expect("a warp outside the window is clamped, not refused");
    shell.pump(&mut |_event| {});

    // Locking is the mode macOS does have, and it is observable through the
    // seam rather than only through the calls it made.
    shell
        .set_pointer_mode(window, PointerMode::Locked)
        .expect("pointer lock");
    assert_eq!(
        shell.window_state(window).expect("state").pointer_mode,
        PointerMode::Locked
    );
    shell
        .set_pointer_mode(window, PointerMode::Free)
        .expect("back to free");
    assert_eq!(
        shell.window_state(window).expect("state").pointer_mode,
        PointerMode::Free,
        "the freeze is desktop-wide, so leaving it set would follow the runner out \
         of this process"
    );

    // Cursor shapes and hiding, which have no seam readback — the contract
    // is that they fail only for a stale handle.
    for cursor in [
        Some(CursorIcon::Crosshair),
        Some(CursorIcon::Text),
        None,
        Some(CursorIcon::Default),
    ] {
        shell.set_cursor(window, cursor).expect("set_cursor");
    }
    println!("crcbl appkit session: pointer modes, cursors and the warp all answered");
}

/// The input method's half of the seam: [`Shell::set_text_input`],
/// [`Shell::set_text_input_area`] and the pre-edit, judged by AppKit.
///
/// # The harness plays the input method
///
/// No input method can be driven on a runner, so this calls the view's
/// own `NSTextInputClient` methods — `setMarkedText:selectedRange:replacementRange:`,
/// `unmarkText`, `insertText:replacementRange:` — the way one does from
/// inside `interpretKeyEvents:`, through
/// [`session_support::mark_text`] and its neighbours. What that proves is
/// everything on this side of the protocol: which windows report a
/// pre-edit, with what cursor, how each one ends, what the input context
/// is restricted to and where the view says the caret is. What it cannot
/// prove is that a real input method gives way to the restriction, which
/// `docs/backlog/shell-input-method-gaps.md` carries.
///
/// # Nothing here needs the keyboard but the last check
///
/// Each call is synchronous and recorded before it returns, so one pump
/// delivers what it caused. Secure event input is held only while the
/// window is **key**, so that check asserts whichever state the window is
/// in rather than being skipped on a runner that never activates.
pub(super) fn text_input(shell: &mut Box<dyn Shell>, window: WindowId) {
    let facts = |step: &str| {
        session_support::text_input_facts(TITLE)
            .unwrap_or_else(|detail| panic!("crcbl appkit session: {step}: {detail}"))
    };
    let mark = |text: &str, cursor: usize| {
        session_support::mark_text(TITLE, text, cursor)
            .unwrap_or_else(|detail| panic!("crcbl appkit session: marking {text:?}: {detail}"));
    };
    let unmark = || {
        session_support::unmark_text(TITLE)
            .unwrap_or_else(|detail| panic!("crcbl appkit session: unmarking: {detail}"));
    };
    let pumped = |shell: &mut Box<dyn Shell>| {
        let mut seen = Vec::new();
        shell.pump(&mut |event| seen.push(event));
        seen
    };

    // --- a window with no field keeps the input method out ---
    let fresh = facts("a new window");
    assert!(
        fresh.roman_only,
        "a window starts with no field, so its input context is held to the keyboard \
         layouts and no input method composes in it: {fresh:?}"
    );
    // A dead key's accent is marked text too, so it is tracked — the input
    // method needs the answers to compose it — and not reported.
    mark("\u{b4}", 1);
    assert!(facts("an accent marked").has_marked_text);
    let seen = pumped(shell);
    assert!(
        preedits(&seen).is_empty(),
        "with no field, marked text is the dead key's and no pre-edit is reported, as on \
         Win32 and Wayland: {:?}",
        preedits(&seen)
    );
    unmark();
    assert!(!facts("the accent unmarked").has_marked_text);
    assert!(
        preedits(&pumped(shell)).is_empty(),
        "nothing was shown, so nothing ends"
    );

    // --- an ordinary field lets every input method in ---
    shell
        .set_text_input(window, Some(TextPurpose::Normal))
        .expect("set_text_input");
    let open = facts("an ordinary field");
    assert!(
        open.allowed_input_sources.is_empty() && !open.roman_only,
        "an ordinary field allows every input source, which is nil: {open:?}"
    );

    // The pre-edit, with its cursor walked from UTF-16 units to bytes:
    // three units in is past か (one unit, three bytes) and the surrogate
    // pair 𠀋 (two units, four bytes), so seven bytes.
    mark("か𠀋な", 3);
    assert_eq!(
        preedits(&pumped(shell)),
        [("か𠀋な".to_owned(), Some(7))],
        "the marked text is the pre-edit, and its cursor is a byte offset on a char boundary"
    );
    unmark();
    assert_eq!(
        preedits(&pumped(shell)),
        [(String::new(), None)],
        "unmarkText ends the pre-edit with an empty one"
    );

    // A commit while text is marked replaces it: the pre-edit ends and
    // the conversion arrives as a commit.
    mark("かな", 2);
    pumped(shell);
    session_support::commit_text(TITLE, "仮名")
        .unwrap_or_else(|detail| panic!("crcbl appkit session: committing: {detail}"));
    let committed = pumped(shell);
    assert_eq!(
        preedits(&committed),
        [(String::new(), None)],
        "{:?}",
        names(&committed)
    );
    assert!(
        committed
            .iter()
            .any(|event| matches!(event, ShellEvent::TextCommit { text, .. } if text == "仮名")),
        "the conversion is committed: {:?}",
        names(&committed)
    );
    assert!(!facts("after the commit").has_marked_text);

    // Clearing the field mid-composition ends the pre-edit the consumer
    // was shown, drops the marked text, and keeps the input method out
    // again.
    mark("かな", 2);
    pumped(shell);
    shell.set_text_input(window, None).expect("set_text_input");
    assert_eq!(
        preedits(&pumped(shell)),
        [(String::new(), None)],
        "a field that goes away ends its composition"
    );
    let closed = facts("the field cleared");
    assert!(closed.roman_only && !closed.has_marked_text, "{closed:?}");

    // --- the caret area places the candidate window ---
    let window_facts = appkit_says("before placing the caret");
    let [x, y, ..] = window_facts.frame;
    let height = window_facts.content_points[1];
    let scale = window_facts.backing_scale;
    let unplaced = facts("no caret area").first_rect;
    assert!(
        near(unplaced, [x, y, 0.0, 0.0]),
        "with no area the candidate window goes to the window's own origin, {:?}, and the \
         view said {unplaced:?}",
        [x, y]
    );
    // A caret line 24 pixels tall whose top is 60 pixels down: the view's
    // rectangle has its origin at the line's *bottom* edge, Y up, in points.
    let area = PhysicalRect::new(40, 60, 200, 24);
    shell
        .set_text_input_area(window, Some(area))
        .expect("set_text_input_area");
    let placed = facts("a caret area").first_rect;
    let want = [
        x + 40.0 / scale,
        y + height - (60.0 + 24.0) / scale,
        200.0 / scale,
        24.0 / scale,
    ];
    assert!(
        near(placed, want),
        "firstRectForCharacterRange: answers the caret area in screen points: asked for \
         {area:?} in a {height}-point view at {scale}x on a window at {:?}, wanted {want:?} \
         and the view said {placed:?}",
        [x, y]
    );
    shell
        .set_text_input_area(window, None)
        .expect("set_text_input_area");
    assert!(
        near(facts("the caret area handed back").first_rect, unplaced),
        "None hands placement back"
    );

    // --- a password field holds secure input while the window is key ---
    if fresh.secure_input {
        println!(
            "crcbl appkit session: secure input was already held when this ran, by \
             something that is not this shell, so whether this shell takes and gives it \
             back cannot be read off the session and is not asserted"
        );
    } else {
        shell
            .set_text_input(window, Some(TextPurpose::Password))
            .expect("set_text_input");
        let focused = shell.window_state(window).expect("state").focused;
        let guarded = facts("a password field");
        assert!(
            guarded.roman_only,
            "a password keeps input methods out: {guarded:?}"
        );
        assert_eq!(
            guarded.secure_input, focused,
            "secure input is held exactly while the window with the password field has the \
             keyboard (focused: {focused}): {guarded:?}"
        );
        shell.set_text_input(window, None).expect("set_text_input");
        assert!(
            !facts("the password field cleared").secure_input,
            "clearing the field gives secure input back, or no other process on the machine \
             can read the keyboard"
        );
        println!(
            "crcbl appkit session: a password field {} secure input with the window {}",
            if focused { "held" } else { "did not hold" },
            if focused { "key" } else { "not key" }
        );
    }
    println!("crcbl appkit session: fields, the pre-edit and the caret area all answered");
}

/// Every pre-edit in `events`, as its text and cursor.
fn preedits(events: &[ShellEvent]) -> Vec<(String, Option<usize>)> {
    events
        .iter()
        .filter_map(|event| match event {
            ShellEvent::TextPreedit { text, cursor, .. } => Some((text.clone(), *cursor)),
            _ => None,
        })
        .collect()
}

/// Whether two `[x, y, width, height]` rectangles agree to well within a
/// backing pixel.
fn near(a: [f64; 4], b: [f64; 4]) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-6)
}

/// The warp, judged by where the **window system** says the pointer ended
/// up.
///
/// # The one piece of arithmetic in this slice that only a real window can check
///
/// A position crosses **three** spaces on its way from the seam to
/// CoreGraphics — the view's own Y-up points, AppKit's Y-up screen points,
/// and Quartz's Y-down global pixels — and getting either reflection wrong
/// puts the cursor the same distance on the *wrong side of the middle*. That
/// is indistinguishable from a working warp for as long as the target
/// happens to be centred, which is exactly what a hand-written fixture would
/// pick.
///
/// # The warp is only half the round trip, and the other half must be posted
///
/// `CGWarpMouseCursorPosition` moves the cursor and generates no event, so
/// there is nothing to read back from the warp itself. The seam converts
/// `target` into Quartz's global space and puts the cursor there;
/// `quartz::cursor` reads back the global point it chose;
/// [`wait_for_pointer`] posts a real `kCGEventMouseMoved` *at that point*,
/// and the backend converts what the window server delivers back into the
/// seam's space. **Both conversions are therefore checked against each
/// other** — a warp that put the cursor in the wrong place posts the move in
/// the wrong place and comes back disagreeing with `target`.
///
/// # Why this is behind the activation gate and [`input`] is not
///
/// It posts. `CGEventPost` hands the event to the session and the session
/// gives it to whatever is frontmost, so running this without the keyboard
/// would move the cursor inside somebody else's application and then fail
/// waiting for a report that was never coming to us — which is the whole
/// failure M5 exists to stop. [`input`] posts nothing and stays unconditional.
pub(super) fn warp_round_trip(shell: &mut Box<dyn Shell>, window: WindowId, size: PhysicalSize) {
    let target = PhysicalPoint::new(f64::from(size.width) * 0.75, f64::from(size.height) * 0.50);
    shell.warp_pointer(window, target).expect("warp_pointer");
    let landed = wait_for_pointer(shell, quartz::cursor(), target);
    println!("crcbl appkit session: warped to {target:?} and landed at {landed:?}");
}

// -----------------------------------------------------------------------
// M4: input the window system generated
// -----------------------------------------------------------------------

/// What a failure to see injected input most likely means, printed with
/// every one of them.
///
/// **Nothing here has run on a Mac.** The one thing that could stop all of
/// it is TCC: macOS 10.14 and later require a process to hold the
/// Accessibility right before it may synthesize keyboard events, and a
/// GitHub runner has nobody to grant one. What is *not* known — and what the
/// first run of this answers — is whether that gate applies when the events
/// are delivered back to the posting process itself, which is the whole of
/// what happens here. If it does, every assertion below fails with this text
/// beside it and the finding is the runner's, not the backend's.
const INJECTION_HINT: &str = "\nNo injected event arriving at all, with the window key and \
     this process frontmost, is the signature of TCC refusing CGEventPost: macOS 10.14+ \
     gates synthetic keyboard events behind the Accessibility right, and a CI runner has \
     nobody to grant one. Whether that gate applies to events posted back to the posting \
     process is what this run answers. If it does, the fallback is \
     `-[NSApplication postEvent:atStart:]`, which needs no permission and still goes through \
     nextEventMatchingMask:, sendEvent:, the first responder and interpretKeyEvents: — \
     everything but the window server's own leg.";

/// Keyboard, text and pointer, all of it generated by the window system
/// rather than by a call into a responder.
///
/// # This is the test M4 exists for
///
/// `TextCommit` on macOS comes out of `insertText:replacementRange:`, which
/// is called **by the input method**, from inside `interpretKeyEvents:`,
/// which `keyDown:` calls on a real key event that `sendEvent:` routed to a
/// first responder whose `inputContext` is non-nil — and that last part is
/// only true because `CrcblView` conforms to `NSTextInputClient`. Every link
/// in that chain was written on a Linux machine and none of them had ever
/// run. The Win32 half of P5C was in exactly this state and its e2e suite
/// found `TranslateMessage` missing from the pump, which is the same defect
/// one platform over.
///
/// # Nothing is posted until this process is the one input goes to
///
/// `CGEventPost` puts the event in the **session's** stream and the session
/// hands it to whatever is frontmost. Posting while another application holds
/// the key window types into that application — on a CI runner, into the
/// job's own shell. So the key window is checked first, by title, and this
/// fails rather than posting if it is not ours.
pub(super) fn injected_input(shell: &mut Box<dyn Shell>, window: WindowId, size: PhysicalSize) {
    // **The one place `-[NSApp keyWindow]` is still the question asked**,
    // because it is the one place the answer changes what may happen: the
    // session hands an injected event to whoever is frontmost. Reached only
    // after `take_activation` said both halves are true, so a failure here
    // is the keyboard moving between that check and this one.
    let before = session_support::key_window()
        .unwrap_or_else(|detail| panic!("crcbl appkit session: before injecting: {detail}"));
    assert_eq!(
        before.title, TITLE,
        "input follows the key window, so nothing may be posted while somebody else has it: \
         {before:?}"
    );

    injected_keys(shell);
    injected_pointer_motion(shell, window, size);
    injected_click_and_scroll(shell);

    println!(
        "crcbl appkit session: the window server's own keyboard, text, pointer, click and \
         scroll all arrived"
    );
}

/// A printable key with the text it commits, and a key that is no character.
fn injected_keys(shell: &mut Box<dyn Shell>) {
    // --- a printable key, and the text it commits ---
    quartz::tap_key(VK_A);
    let typed = collect_until(shell, "the injected 'a' and its release", |seen| {
        seen.iter()
            .filter(|event| matches!(event, ShellEvent::Key { .. }))
            .count()
            >= 2
    });
    let typed_keys = keys(&typed);
    assert_eq!(
        typed_keys[0].0,
        u32::from(VK_A),
        "the scan code is the `kVK_*` the event carried: {:?}",
        names(&typed)
    );
    assert_eq!(
        typed_keys[0].1,
        Some(KeyCode::KeyA),
        "the physical position"
    );
    assert_eq!(typed_keys[0].3, ButtonState::Pressed);
    assert!(!typed_keys[0].4, "the first press is not a repeat");
    assert_eq!(
        typed_keys[0].2,
        Keysym::from_char('a'),
        "the layout's symbol, lowercased so a rebind menu reads the same as it does on Linux"
    );
    assert_eq!(typed_keys[1].3, ButtonState::Released);

    let committed: String = typed
        .iter()
        .filter_map(|event| match event {
            ShellEvent::TextCommit { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        committed,
        "a",
        "**the first text this backend has ever committed from a real keystroke.** It needs \
         `sendEvent:` to route the event to the first responder, `keyDown:` to hand it to \
         `interpretKeyEvents:`, and the view's `inputContext` to be non-nil — which it is \
         only because CrcblView conforms to NSTextInputClient. The events that did arrive \
         were {:?}",
        names(&typed)
    );

    // --- and a key that is not a character ---
    quartz::tap_key(VK_UP_ARROW);
    let arrow = collect_until(shell, "the injected arrow key", |seen| {
        seen.iter()
            .any(|event| matches!(event, ShellEvent::Key { .. }))
    });
    let arrow_keys = keys(&arrow);
    assert_eq!(
        arrow_keys[0].1,
        Some(KeyCode::ArrowUp),
        "{:?}",
        names(&arrow)
    );
    assert_eq!(arrow_keys[0].0, u32::from(VK_UP_ARROW));
    assert!(
        !names(&arrow).contains(&"TextCommit"),
        "an arrow key moves a cursor; it is not a character in a text field, and a backend \
         reading `-[NSEvent characters]` instead of asking the input method would commit one \
         here: {:?}",
        names(&arrow)
    );
}

/// A posted move: the position it reaches and the raw delta beside it.
fn injected_pointer_motion(shell: &mut Box<dyn Shell>, window: WindowId, size: PhysicalSize) {
    // --- the pointer, moved by the window server ---
    //
    // Parked inside the window with the seam's own warp first, because a
    // mouse-moved event goes to the window under the cursor: posting motion
    // while the cursor sits over some other application's window is a test of
    // that application.
    //
    // **This is the call that failed on the first macOS run**, and the
    // reason is worth keeping next to it: the cursor is already inside the
    // window by now, so this warp crosses no boundary — no `mouseEntered:`,
    // and a warp generates no `mouseMoved:` either, so the old version waited
    // ten seconds for an event nothing had asked for.
    // [`wait_for_pointer`] posts the question now instead of assuming the
    // warp was one.
    let target = PhysicalPoint::new(f64::from(size.width) * 0.25, f64::from(size.height) * 0.25);
    shell.warp_pointer(window, target).expect("warp_pointer");
    let parked = wait_for_pointer(shell, quartz::cursor(), target);

    // **Identified by how far it went, not by being the last one.**
    // `wait_for_pointer` posts a move at the parked point on every turn
    // until one is reported, and the last of those can still be in flight
    // when this starts collecting — so "the most recent `PointerMotion`" can
    // be a stale report of `parked`, which would then be compared against
    // itself. `NUDGE` is far enough outside that ambiguity that a report of
    // it cannot be one of them, which is the same rule the Win32 suite
    // arrived at: on a live desktop, find your own event by its payload.
    //
    // The filter takes the **distance** and the assertions below take the
    // **direction**, deliberately: a backend that reflected the Y would
    // report a point `NUDGE.1` on the wrong side of `parked`, which this
    // admits and the assertion catches. Filtering on direction would have
    // hidden exactly the bug this is here for.
    let from = quartz::cursor();
    quartz::move_mouse_by(from, NUDGE);
    let reach = (NUDGE.0.abs() as f64 / 2.0, NUDGE.1.abs() as f64 / 2.0);
    let injected = |event: &ShellEvent| match event {
        ShellEvent::PointerMotion {
            abs: Some(at),
            raw_delta: Some(delta),
            ..
        } if (at.x - parked.x).abs() >= reach.0 && (at.y - parked.y).abs() >= reach.1 => {
            Some((*at, *delta))
        }
        _ => None,
    };
    let moved = collect_until(shell, "the injected motion", |seen| {
        seen.iter().any(|event| injected(event).is_some())
    });
    let (at, delta) = moved
        .iter()
        .rev()
        .find_map(injected)
        .expect("just waited for it");
    // **The asymmetry `appkit::pointer` exists to make visible, observed at
    // last.** `locationInWindow` is Y-up and is flipped into this seam's
    // Y-down space; the delta beside it is Quartz's own, which is Y-down
    // already and must *not* be flipped. So this move — right and up the
    // screen — has to come back as a larger window X, a **smaller** window
    // Y, and a delta whose second component is still negative. A backend
    // that reflected the delta as well as the position passes the first half
    // and fails the second, and the symptom in a game is an inverted
    // first-person camera.
    assert!(
        at.x > parked.x && at.y < parked.y,
        "the cursor was moved right and up the screen by {NUDGE:?} from {parked:?} and the \
         window reported {at:?}; the desktop is {:?} and the events were {:?}",
        quartz::cursor(),
        names(&moved)
    );
    assert!(
        delta.0 > 0.0 && delta.1 < 0.0,
        "the raw delta beside it is Quartz's own, unflipped: this move set \
         kCGMouseEventDeltaX/Y to {NUDGE:?} and the seam reported {delta:?}. (0, 0) means \
         the posted event carried no delta at all — CGEventCreateMouseEvent computes none, \
         which is what the run before this one found. A *positive* second component with \
         the position above correct is the delta being reflected into the position's Y-up \
         convention, which is an inverted camera. A negative *first* component is deltaX \
         and deltaY being read from each other's field."
    );
    // Proportion, on top of the signs, and it is scale-independent on
    // purpose: `-[NSEvent deltaX]` is documented in device-independent
    // points while the field set above is in the event stream's own units,
    // and nothing here can say whether a Retina host scales between the two.
    // A uniform factor is a fact about the display rather than a defect and
    // passes; one axis scaled differently from the other is a defect and
    // does not. The signs above have already ruled out reflection and swap,
    // so this is the remaining way the pair can be wrong.
    let asked = NUDGE.0 as f64 / NUDGE.1 as f64;
    let got = delta.0 / delta.1;
    assert!(
        (got - asked).abs() <= asked.abs() * 0.05,
        "the delta's two axes are out of proportion with each other: {NUDGE:?} was posted \
         and {delta:?} came back, a ratio of {got} where {asked} was asked for. The signs \
         are right, so this is one axis being scaled and the other not"
    );
}

/// One click and one wheel notch, wherever the cursor now is.
fn injected_click_and_scroll(shell: &mut Box<dyn Shell>) {
    // --- a click, and a scroll ---
    let at = quartz::cursor();
    quartz::click(at.x, at.y);
    let clicked = collect_until(shell, "the injected click", |seen| {
        seen.iter()
            .filter(|event| matches!(event, ShellEvent::Button { .. }))
            .count()
            >= 2
    });
    let buttons: Vec<_> = clicked
        .iter()
        .filter_map(|event| match event {
            ShellEvent::Button { button, state, .. } => Some((*button, *state)),
            _ => None,
        })
        .collect();
    assert_eq!(
        buttons,
        vec![
            (PointerButton::Left, ButtonState::Pressed),
            (PointerButton::Left, ButtonState::Released),
        ],
        "one click, two events: {:?}",
        names(&clicked)
    );

    quartz::scroll_lines(1);
    let scrolled = collect_until(shell, "the injected scroll", |seen| {
        seen.iter()
            .any(|event| matches!(event, ShellEvent::Wheel { .. }))
    });
    let wheel = scrolled
        .iter()
        .find_map(|event| match event {
            ShellEvent::Wheel { delta, .. } => Some(*delta),
            _ => None,
        })
        .expect("just waited for it");
    // **The unit, not the sign.** `kCGScrollEventUnitLine` produces an
    // `NSEvent` whose `hasPreciseScrollingDeltas` is `NO`, which is the whole
    // of what decides `Lines` against `Pixels` — and that is the branch worth
    // pinning. The *sign* is not: "natural" scrolling is a per-user system
    // preference that inverts it, so an assertion on it would be an assertion
    // about the runner's settings.
    // `docs/backlog/shell-appkit-unverified.md` carries the horizontal sign
    // as unverified for the same reason.
    match wheel {
        ScrollDelta::Lines { x, y } => {
            assert_eq!(x, 0.0, "a vertical notch has no horizontal component");
            assert!(
                y != 0.0,
                "a notch of one line is not zero lines, and a zero here is far more likely \
                 to be this harness than the backend: it means the amount never reached \
                 CGEventCreateScrollWheelEvent. `wheel1` is that function's last **named** \
                 parameter and only `wheel2`/`wheel3` are variadic, so a declaration that \
                 starts its `...` one parameter early passes the amount on the stack while \
                 the callee reads register w3 — which is exactly how this assertion first \
                 went red. Check the declaration before suspecting `appkit::events`."
            );
        }
        other => panic!(
            "a line-unit scroll wheel event is Lines and not {other:?}; a backend reading \
             hasPreciseScrollingDeltas backwards would report a trackpad's pixels here: {:?}",
            names(&scrolled)
        ),
    }
}

/// Every key event in `events`, flattened for assertion.
///
/// Fails rather than answering an empty list: every caller indexes it, and
/// "the slice was empty" is a worse message than the one the wait already
/// printed.
fn keys(events: &[ShellEvent]) -> Vec<(u32, Option<KeyCode>, Keysym, ButtonState, bool)> {
    let keys: Vec<_> = events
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
        .collect();
    assert!(!keys.is_empty(), "no key events in {:?}", names(events));
    keys
}

/// The names of everything in `events`, for a failure message.
fn names(events: &[ShellEvent]) -> Vec<&'static str> {
    events.iter().map(ShellEvent::name).collect()
}

/// Pumps until everything collected so far satisfies `enough`, and answers
/// all of it.
///
/// A deadline and a poll rather than a sleep, which
/// `docs/process.md` makes the rule for anything asynchronous — and
/// here the asynchronous thing is the **window server**, which is the case
/// the rule was written for. Everything is kept rather than only the
/// matching event, because the assertions that follow need to see what
/// *else* arrived: a CI runner is a real desktop and an event this process
/// did not cause can turn up at any moment.
fn collect_until(
    shell: &mut Box<dyn Shell>,
    what: &str,
    mut enough: impl FnMut(&[ShellEvent]) -> bool,
) -> Vec<ShellEvent> {
    let started = Instant::now();
    let mut seen = Vec::new();
    loop {
        shell.pump(&mut |event| seen.push(event));
        if enough(&seen) {
            return seen;
        }
        assert!(
            started.elapsed() < DEADLINE,
            "crcbl appkit session: waited {DEADLINE:?} for {what} and it never came; the \
             events that did arrive were {:?}.{INJECTION_HINT}",
            names(&seen)
        );
        shell.wait_events(Some(Duration::from_millis(20)));
    }
}

/// Posts a mouse-moved at `post_at` until the window system reports where
/// the pointer is, and answers the position it reported.
///
/// A loop of its own rather than [`wait_for`](super::harness::wait_for),
/// because this one needs the event's **payload** and that function's own
/// pump has already discarded it by the time its predicate runs.
///
/// # A warp is not an event, and the first macOS run proved it twice over
///
/// This used to warp and then wait, which is a category error:
/// **`CGWarpMouseCursorPosition` moves the cursor and posts nothing.** Apple
/// documents it that way, and the run showed both halves of what that means
/// in one log. [`input`] warps *outside* the window and then to a point
/// inside it, and passed — because AppKit re-evaluates its tracking areas
/// against where the cursor actually is, so crossing the boundary produces a
/// `mouseEntered:` and therefore a `PointerFocus` with a position, warp or no
/// warp. [`injected_input`] then warped from one point inside the window to
/// another, crossed nothing, and waited ten seconds for an event that was
/// never going to exist:
///
/// ```text
/// waited 10s for the pointer to be reported somewhere after a warp and
/// nothing arrived; the events that did were ["MonitorsChanged"]
/// ```
///
/// So the warp is left to do its own job — moving the cursor, which is the
/// thing [`Shell::warp_pointer`] promises — and the *question* is asked with
/// a real `kCGEventMouseMoved` through the window server, which is the same
/// machinery the click and the wheel already use. Posted every turn rather
/// than once: `CGWarpMouseCursorPosition` suppresses local events for a
/// short interval afterwards, and a single post swallowed by that window
/// would be a flake rather than a finding.
///
/// Either event answers. `PointerFocus` comes from the tracking area,
/// registered `NSTrackingActiveAlways`, so it fires whether or not this
/// process is frontmost; `PointerMotion` additionally needs the window to be
/// **key**, because macOS sends mouse-moved events only to a key window that
/// has asked for them.
///
/// # `want` is what makes a report *this* report, and taking the freshest
/// one instead was a flake
///
/// This used to accept the first position of any value, on the reasoning
/// that the freshest report describes where the cursor was just put. It does
/// not, and CI showed it: `warp_round_trip` asked for x = 480 in a 640×480
/// window and was told 320, which is the window's exact **centre** —
/// `PointerMode::Locked` warps there before it freezes the cursor
/// (`appkit::input::centre_pointer`), [`input`] leaves that lock behind
/// without pumping, and AppKit re-evaluates its tracking areas against a
/// warp. So a truthful report of where the cursor was one step ago was still
/// in flight, arrived first, and was read as the answer to a question asked
/// after it.
///
/// Draining before the warp would not fix it — the window server delivers
/// asynchronously, so the stale report need not have *arrived* yet by the
/// time anything drains. The position it carries is the only thing that
/// distinguishes it, which is the rule the Win32 suite reached first and the
/// nudge below already follows: **on a live desktop, identify your own event
/// by its payload.**
///
/// It keeps its teeth in the direction that matters. A backend that converts
/// the position wrongly reports the same wrong point every turn, never
/// matches, and fails on the deadline below with every position it saw
/// printed — the reflection this exists to catch cannot slip through, since
/// [`POINTER_SLACK`] is a few pixels and a reflection is off by hundreds.
fn wait_for_pointer(
    shell: &mut Box<dyn Shell>,
    post_at: quartz::Point,
    want: PhysicalPoint,
) -> PhysicalPoint {
    let started = Instant::now();
    let mut seen = Vec::new();
    let mut reported: Vec<PhysicalPoint> = Vec::new();
    loop {
        quartz::move_mouse(post_at.x, post_at.y);
        let mut landed = None;
        shell.pump(&mut |event: ShellEvent| {
            seen.push(event.name());
            match event {
                ShellEvent::PointerFocus {
                    entered: true,
                    position: Some(at),
                    ..
                }
                | ShellEvent::PointerMotion { abs: Some(at), .. } => {
                    reported.push(at);
                    if (at.x - want.x).abs() <= POINTER_SLACK
                        && (at.y - want.y).abs() <= POINTER_SLACK
                    {
                        landed = Some(at);
                    }
                }
                _ => {}
            }
        });
        if let Some(at) = landed {
            return at;
        }
        assert!(
            started.elapsed() < DEADLINE,
            "crcbl appkit session: waited {DEADLINE:?} for the pointer to be reported at \
             {want:?}. A kCGEventMouseMoved was posted at {post_at:?} on every turn of \
             that wait; the positions that came back were {reported:?} and the events \
             that arrived were {seen:?}. What AppKit says about this window: {:?}.\n\
             Read the reported positions first, because they separate the mechanisms:\n\
             * **Positions arrived, none of them {want:?}.** The conversion is wrong \
             rather than absent. A Y that is the window's height minus the one asked \
             for is a missing flip; an X that matches while the Y does not is the \
             desktop reflection rather than the window one; both wrong by the window's \
             origin is the screen's space reaching the seam unconverted.\n\
             * **No positions at all, and nothing was posted.** \
             CGWarpMouseCursorPosition generates no event, so a wait that relies on the \
             warp alone sees nothing — that is what this function was rewritten to stop \
             doing. If the posted move is also arriving nowhere, CGEventPost is being \
             refused, which is TCC and which the injected keyboard above would have \
             failed on first.\n\
             * **No PointerFocus and no PointerMotion, with the post landing.** The \
             NSTrackingArea is not delivering; it is registered NSTrackingActiveAlways \
             and NSTrackingInVisibleRect, so it should fire even for an inactive \
             application.\n\
             * **A PointerFocus with no PointerMotion.** acceptsMouseMovedEvents is off, \
             or the window is not key — read is_key in the facts above rather than \
             guessing, because both are printed there.",
            session_support::activation(TITLE)
        );
        shell.wait_events(Some(Duration::from_millis(20)));
    }
}
