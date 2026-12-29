//! Keyboard, IME, pointer, cursor, and warp tests for the Win32 shell.

use crcbl_core::KeyCode;
use crcbl_core::input::{
    ButtonState,
    Keysym,
    PointerButton,
    Scancode,
    ScrollDelta,
};

use super::super::super::ffi::{
    self,
    Handle,
    Lparam,
    Rect,
    msg,
    value,
};
use super::super::Win32Shell;
use super::desktop::shell;
use super::harness::{
    focus_and_confirm,
    hwnd_of,
    send_focus,
    send_key,
    window,
};
use crate::{
    CursorIcon,
    LogicalSize,
    PhysicalPoint,
    PointerMode,
    Shell,
    ShellEvent,
    TextPurpose,
    WindowDesc,
};

/// `VK_W`, which is the letter's virtual key on every layout that has one.
const VK_W: usize = 0x57;

/// `VK_UP`.
const VK_UP: usize = 0x26;

/// Sends a mouse message with two coordinates packed into `lParam`.
fn send_mouse(hwnd: Handle, message: u32, w_param: usize, x: i32, y: i32) {
    let l_param = (((y as u16 as usize) << 16) | (x as u16 as usize)) as Lparam;
    // SAFETY: a mouse message to this shell's own window, with the packed
    // coordinate encoding `winuser.h` documents.
    unsafe { ffi::SendMessageW(hwnd, message, w_param, l_param) };
}

/// Sends the `WM_MOUSELEAVE` a real pointer leaving would produce.
///
/// The one-shot notification this backend arms with `TrackMouseEvent`, sent
/// by hand because CI has no mouse to move out — and, at the *start* of a
/// test, the only way to put the derived "is the pointer inside?" state on a
/// known edge when a real cursor may already be over the window.
fn send_leave(hwnd: Handle) {
    // SAFETY: a pointer-crossing message to this shell's own window, with
    // the `wParam`/`lParam` of zero `winuser.h` documents for it.
    unsafe { ffi::SendMessageW(hwnd, msg::MOUSE_LEAVE, 0, 0) };
}

/// Every [`ShellEvent::Key`] one pump produced, flattened for assertion.
fn pump_keys(
    shell: &mut Win32Shell,
) -> Vec<(Scancode, Option<KeyCode>, Keysym, ButtonState, bool)> {
    let mut keys = Vec::new();
    shell.pump(&mut |event| {
        if let ShellEvent::Key {
            scancode,
            key_code,
            keysym,
            state,
            repeat,
            ..
        } = event
        {
            keys.push((scancode, key_code, keysym, state, repeat));
        }
    });
    keys
}

/// The rectangle the cursor is currently clipped to.
fn clip_rect() -> Rect {
    let mut rect = Rect::default();
    // SAFETY: `rect` is a live, initialised `RECT` the call writes into.
    unsafe { ffi::GetClipCursor(&raw mut rect) };
    rect
}

/// The whole desktop, as one rectangle.
///
/// The origin is read rather than assumed to be zero: a monitor to the left
/// of the primary puts the virtual screen's left edge at a negative
/// coordinate, and a test that assumed the origin would pass on this
/// developer's desk and fail on somebody else's.
fn virtual_screen() -> Rect {
    // SAFETY: four metric queries by value; each reads no memory of ours
    // and answers zero for an index it does not know.
    unsafe {
        let left = ffi::GetSystemMetrics(value::SM_X_VIRTUAL_SCREEN);
        let top = ffi::GetSystemMetrics(value::SM_Y_VIRTUAL_SCREEN);
        Rect {
            left,
            top,
            right: left + ffi::GetSystemMetrics(value::SM_CX_VIRTUAL_SCREEN),
            bottom: top + ffi::GetSystemMetrics(value::SM_CY_VIRTUAL_SCREEN),
        }
    }
}

/// The rectangle a confined pointer should be held to, read **now**.
///
/// Both halves move underneath a test: the desktop can reposition a window,
/// and this runner changes its display set mid-run — the behaviour that
/// made [`Win32Shell::refresh_clip`] refuse a degenerate refresh. Capturing
/// either half early and comparing it later turns a desktop change into a
/// failure of whatever assertion happened to be running, which is how
/// `minimizing_a_captured_window_releases_the_clip` failed twice on CI for
/// commits that touched no shell code. Callers read this immediately before
/// they assert, so the comparison is against the desktop that exists.
fn confined_to_client(hwnd: Handle) -> Rect {
    super::super::input::client_screen_rect(hwnd)
        .expect("a live window has a client rectangle")
        .intersect(virtual_screen())
}

/// The cursor's display count, read without changing it.
///
/// There is no read-only accessor: `ShowCursor` returns the count *after*
/// its own adjustment, so the only way to see it is to move it and put it
/// back. The pair is balanced, which is exactly what the code under test has
/// to be as well.
fn cursor_display_count() -> i32 {
    // SAFETY: two integers by value; neither call can fail, and together
    // they leave the count where they found it.
    unsafe {
        let raised = ffi::ShowCursor(1);
        ffi::ShowCursor(0);
        raised - 1
    }
}

#[test]
#[ignore = "opens windows on the real desktop: run-win32-e2e.ps1 runs it"]
fn a_key_press_carries_its_position_its_symbol_and_its_repeat_flag() {
    // The real window procedure, the real scan-code table, the real
    // `GetKeyboardState` and the real `MapVirtualKeyW` — driven by a
    // message CI has no keyboard to send.
    let mut shell = shell();
    let window = window(&mut shell);
    shell.pump(&mut |_| {});
    let hwnd = hwnd_of(&shell, window);

    send_key(hwnd, msg::KEY_DOWN, VK_W, 0x0011, false, false);
    send_key(hwnd, msg::KEY_DOWN, VK_W, 0x0011, false, true);
    send_key(hwnd, msg::KEY_UP, VK_W, 0x0011, false, true);
    // An extended key, which is the half a dropped `E0` bit gets wrong.
    send_key(hwnd, msg::KEY_DOWN, VK_UP, 0x0048, true, false);

    let keys = pump_keys(&mut shell);
    assert_eq!(keys.len(), 4, "{keys:?}");
    let (scancode, key_code, keysym, state, repeat) = keys[0];
    assert_eq!(scancode, Scancode(0x0011));
    assert_eq!(key_code, Some(KeyCode::KeyW));
    assert_eq!(state, ButtonState::Pressed);
    assert!(!repeat, "the first press is not a repeat");
    assert_eq!(
        keysym.to_char(),
        Some('w'),
        "a US layout labels this key w; a different layout is a different \
             letter and still a character"
    );

    assert!(keys[1].4, "the second press is the system repeating it");
    assert_eq!(keys[2].3, ButtonState::Released);
    assert!(
        !keys[2].4,
        "bit 30 is always set on a release and must not be read there"
    );

    assert_eq!(keys[3].0, Scancode(0xE048), "the E0 prefix is folded in");
    assert_eq!(keys[3].1, Some(KeyCode::ArrowUp));
    assert_eq!(keys[3].2, Keysym(0xFF52), "XK_Up, from the named table");
}

#[test]
#[ignore = "opens windows on the real desktop: run-win32-e2e.ps1 runs it"]
fn a_key_injected_with_no_scan_code_is_named_from_its_virtual_key() {
    /// `VK_CONTROL`, the generic one a key message carries.
    const VK_CONTROL: usize = 0x11;
    /// `VK_ESCAPE`.
    const VK_ESCAPE: usize = 0x1B;
    let mut shell = shell();
    let window = window(&mut shell);
    shell.pump(&mut |_| {});
    let hwnd = hwnd_of(&shell, window);

    // What SendKeys, a remote desktop client or AutoHotkey sends: the virtual
    // key and a zero scan code, with the extended flag where it set one.
    send_key(hwnd, msg::KEY_DOWN, VK_ESCAPE, 0, false, false);
    send_key(hwnd, msg::KEY_DOWN, VK_UP, 0, false, false);
    send_key(hwnd, msg::KEY_DOWN, VK_CONTROL, 0, true, false);

    let keys = pump_keys(&mut shell);
    assert_eq!(keys.len(), 3, "{keys:?}");
    assert_eq!(keys[0].1, Some(KeyCode::Escape));
    assert_eq!(keys[0].0, Scancode(0), "the scan code the message carried");
    // The real `MapVirtualKeyW` answers the keypad's byte for the arrow; the
    // virtual key is what puts it back on the navigation block.
    assert_eq!(keys[1].1, Some(KeyCode::ArrowUp));
    assert_eq!(keys[2].1, Some(KeyCode::ControlRight));
    assert_eq!(keys[2].0, Scancode(0xE000));
}

#[test]
#[ignore = "opens windows on the real desktop: run-win32-e2e.ps1 runs it"]
fn a_key_the_input_method_consumed_reaches_the_consumer_on_neither_edge() {
    /// `VK_BACK`.
    const VK_BACK: usize = 0x08;
    /// `VK_A`.
    const VK_A: usize = 0x41;
    let process = usize::from(value::VK_PROCESS_KEY);
    let mut shell = shell();
    let window = window(&mut shell);
    shell.pump(&mut |_| {});
    let hwnd = hwnd_of(&shell, window);

    // Backspace inside a composition, released under its real virtual key;
    // then Enter committing it, released as VK_PROCESSKEY as well.
    send_key(hwnd, msg::KEY_DOWN, process, 0x000E, false, false);
    send_key(hwnd, msg::KEY_UP, VK_BACK, 0x000E, false, true);
    send_key(hwnd, msg::KEY_DOWN, process, 0x001C, false, false);
    send_key(hwnd, msg::KEY_UP, process, 0x001C, false, true);
    // And a key the input method let through, which is still a key.
    send_key(hwnd, msg::KEY_DOWN, VK_W, 0x0011, false, false);

    let keys = pump_keys(&mut shell);
    assert_eq!(keys.len(), 1, "only W is the consumer's: {keys:?}");
    assert_eq!(keys[0].1, Some(KeyCode::KeyW));

    // A focus loss forgets a consumed press: the release of that key, once
    // the keyboard is back, belongs to a press made elsewhere and is a key.
    focus_and_confirm(&mut shell, window, hwnd);
    send_key(hwnd, msg::KEY_DOWN, process, 0x001E, false, false);
    send_focus(hwnd, false);
    shell.pump(&mut |_| {});
    send_key(hwnd, msg::KEY_UP, VK_A, 0x001E, false, true);
    let keys = pump_keys(&mut shell);
    assert_eq!(keys.len(), 1, "the release is reported: {keys:?}");
    assert_eq!(keys[0].1, Some(KeyCode::KeyA));
    assert_eq!(keys[0].3, ButtonState::Released);
}

#[test]
#[ignore = "opens windows on the real desktop: run-win32-e2e.ps1 runs it"]
fn typing_commits_text_and_a_control_key_commits_nothing() {
    let mut shell = shell();
    let window = window(&mut shell);
    shell.pump(&mut |_| {});
    let hwnd = hwnd_of(&shell, window);

    // A BMP character, then a surrogate pair, then the carriage return
    // Windows really does deliver when Enter is pressed.
    for unit in [
        u32::from(b'a'),
        0x3042, // あ
        0xD83C, // 🎮, high half
        0xDFAE, // 🎮, low half
        0x000D, // Enter
        0x0008, // Backspace
    ] {
        // SAFETY: `WM_CHAR` to this shell's own window, with `wParam` the
        // UTF-16 code unit the system would have put there.
        unsafe { ffi::SendMessageW(hwnd, msg::CHAR, unit as usize, 0) };
    }

    let mut text = String::new();
    shell.pump(&mut |event| {
        if let ShellEvent::TextCommit { text: piece, .. } = event {
            text.push_str(&piece);
        }
    });
    assert_eq!(
        text, "aあ🎮",
        "the pair is one character and the controls are not text"
    );
}

#[test]
#[ignore = "opens windows on the real desktop: run-win32-e2e.ps1 runs it"]
fn the_pointer_enters_moves_clicks_scrolls_and_leaves() {
    /// Where this test's **first** movement puts the pointer, and therefore
    /// the position the arrival derived from it carries.
    ///
    /// This is the payload that identifies a crossing as ours: a real
    /// movement reports where the physical cursor actually is, so no event
    /// the desktop contributes carries this point.
    const ARRIVED_AT: PhysicalPoint = PhysicalPoint::new(40.0, 30.0);
    /// Where the **second** movement puts it. No arrival may carry this:
    /// the pointer is already inside by then, and `TrackMouseEvent` is
    /// re-armed only on a transition.
    const MOVED_TO: PhysicalPoint = PhysicalPoint::new(41.0, 31.0);

    let mut shell = shell();
    let window = window(&mut shell);
    let hwnd = hwnd_of(&shell, window);

    // **A Windows desktop has a real cursor on it, and it is somewhere.**
    // Showing a window under it delivers a genuine `WM_MOUSEMOVE` that
    // derives the arrival before this test sends anything, so the first
    // synthetic movement below is then not the first movement at all. That
    // is not a runner quirk — it is true of any machine where the pointer
    // happens to be over the new window, this developer's included.
    //
    // The leave is what puts the derived state on a known edge: the backend
    // ignores one for a pointer it already thinks is outside, so this is
    // either a no-op or exactly the transition needed. Nothing here moves the
    // cursor, which would only trade one assumption about the environment for
    // another.
    //
    // # The drain comes *before* the leave, and the order is the whole fix
    //
    // It used to be the other way round, and a `windows-latest` run collected
    // `[(false, None)]` — a leave with no arrival in front of it. The
    // sequence explains itself once written out: the leave marked the pointer
    // outside, then the discarding pump dispatched a **real** `WM_MOUSEMOVE`
    // the desktop had queued, which derived the arrival and threw it away,
    // and the synthetic movements that followed found the pointer already
    // inside. The runner delivers real motion every few milliseconds, so this
    // was never a rare interleaving.
    //
    // Draining first and leaving second closes the gap completely, because
    // `send_mouse` and `send_leave` are `SendMessageW`: they call the window
    // procedure **synchronously**, and nothing between the leave and the
    // first movement pumps. No queued message can be processed in that
    // window, so the arrival below is derived from this test's own movement
    // and from nothing else. What the desktop queued meanwhile is dispatched
    // during the collecting pump — *after* everything sent here, because
    // `pump` translates what the procedure recorded in the order it recorded
    // it. What that does **not** buy is a known position in the sequence:
    // the discarding pump above runs before any of it and can leave a
    // crossing of the desktop's in front, which is what the assertions below
    // are written around.
    shell.pump(&mut |_| {});
    let frame = super::super::input::client_screen_rect(hwnd).expect("a live window has one");
    send_leave(hwnd);

    // A movement into a window nothing has been over is an arrival, and
    // Windows sends no message for that — it is derived.
    send_mouse(hwnd, msg::MOUSE_MOVE, 0, 40, 30);
    send_mouse(hwnd, msg::MOUSE_MOVE, 0, 41, 31);
    // A press and its release, which also takes and gives back the capture.
    send_mouse(hwnd, msg::L_BUTTON_DOWN, 0, 41, 31);
    send_mouse(hwnd, msg::L_BUTTON_UP, 0, 41, 31);
    // The thumb button, whose identity is in the *high* word.
    send_mouse(hwnd, msg::X_BUTTON_DOWN, 1 << 16, 41, 31);
    send_mouse(hwnd, msg::X_BUTTON_UP, 1 << 16, 41, 31);
    // The wheel, whose position is in **screen** coordinates.
    send_mouse(
        hwnd,
        msg::MOUSE_WHEEL,
        (120usize) << 16,
        frame.left + 41,
        frame.top + 31,
    );
    send_leave(hwnd);

    // Collected rather than compared position by position: a runner whose
    // physical cursor happens to sit over the window contributes real
    // messages of its own, and the claim under test is that ours produced
    // the events below — not that nothing else did.
    let mut names = Vec::new();
    let mut motions = Vec::new();
    let mut buttons = Vec::new();
    let mut wheel = None;
    // Every crossing, carried with the number of movements seen ahead of
    // it. That count is what pairs an arrival with the movement it was
    // derived from: the procedure pushes the derived arrival *before* the
    // motion that triggered it, so the motion sits at exactly that index.
    // Kept alongside rather than compared on the spot so the failure can
    // print both sides.
    let mut crossings: Vec<(bool, Option<PhysicalPoint>, usize)> = Vec::new();
    shell.pump(&mut |event| {
        names.push(event.name());
        match event {
            ShellEvent::PointerMotion { abs, raw_delta, .. } => {
                motions.push(abs);
                assert_eq!(raw_delta, None, "WM_MOUSEMOVE is not raw motion");
            }
            ShellEvent::Button {
                button,
                state,
                position,
                ..
            } => buttons.push((button, state, position)),
            ShellEvent::Wheel {
                delta, position, ..
            } => wheel = Some((delta, position)),
            ShellEvent::PointerFocus {
                entered, position, ..
            } => crossings.push((entered, position, motions.len())),
            _ => {}
        }
    });

    // **Our own crossings are found by their payload, never by their
    // index**, and nothing at all is claimed about the ones the desktop
    // contributes.
    //
    // # Three runs, three failures, and the fourth shape is different in kind
    //
    // This assertion has now been rewritten three times, each version
    // assuming a slightly quieter machine than the last, and `windows-latest`
    // voted against every one. The last of them required the first crossing
    // to be an arrival, and came back with:
    //
    // ```text
    // the first crossing after a leave is the arrival:
    //   [(false, None), (true, Some(PhysicalPoint { x: 40.0, y: 30.0 })), (false, None)]
    //   out of ["PointerFocus", "PointerFocus", "PointerMotion", "PointerMotion",
    //           "Button", ×4, "Wheel", "PointerFocus", "Focus"]
    // ```
    //
    // A leave in front, then our arrival at the injected point, then our
    // leave. The discarding pump above had dispatched a real `WM_MOUSEMOVE`
    // whose derived arrival it threw away, so `send_leave` was a genuine
    // transition rather than the no-op it is on a still desktop — and a
    // crossing nothing in this test's own sequence accounts for was sitting
    // ahead of everything.
    //
    // So the shape changed rather than tightening again: **a live desktop is
    // entitled to insert crossings before, between and after ours**, and any
    // claim about position-in-the-sequence is a claim that it held still.
    // What this test injected is identifiable — the arrival it derives
    // carries [`ARRIVED_AT`], which is a point no real movement reports —
    // so the property is stated about that pair and about nothing else:
    //
    // * an arrival carries the position this test moved to,
    // * the movement it was derived from is the very next motion in the
    //   stream, since the procedure pushes the arrival ahead of it,
    // * the crossing straight after it is a leave carrying no position —
    //   this test's own, and nothing can be dispatched between the two
    //   because every `send_*` here is a synchronous `SendMessageW`, and
    // * **no arrival carries [`MOVED_TO`]**, which is the one-shot claim:
    //   `TrackMouseEvent` is re-armed only on a transition, so a backend
    //   deriving an arrival per movement would announce the second movement
    //   as an arrival too.
    let ours = crossings
        .iter()
        .position(|(entered, at, _)| *entered && *at == Some(ARRIVED_AT))
        .unwrap_or_else(|| {
            panic!(
                "no arrival carried {ARRIVED_AT:?}, which is where this test's first \
                     movement put the pointer: {crossings:?} out of {names:?}"
            )
        });
    let derived_from = crossings[ours].2;
    assert_eq!(
        motions.get(derived_from).copied(),
        Some(Some(ARRIVED_AT)),
        "an arrival carries the position of the movement it was derived from, and that \
             movement is still delivered: motion {derived_from} of {motions:?}. Events {names:?}"
    );
    assert_eq!(
        crossings
            .get(ours + 1)
            .map(|(entered, at, _)| (*entered, *at)),
        Some((false, None)),
        "the leave this test sent follows its arrival and carries no position; every \
             message between the two is a synchronous SendMessageW, so nothing else can be \
             dispatched in there: {crossings:?} out of {names:?}"
    );
    assert!(
        !crossings
            .iter()
            .any(|(entered, at, _)| *entered && *at == Some(MOVED_TO)),
        "the pointer was already inside by the second movement, so {MOVED_TO:?} is a \
             movement and not an arrival; announcing it would mean TrackMouseEvent is re-armed \
             per message rather than per transition: {crossings:?} out of {names:?}"
    );
    assert!(motions.contains(&Some(MOVED_TO)), "{motions:?}");
    assert_eq!(
        buttons,
        vec![
            (PointerButton::Left, ButtonState::Pressed, Some(MOVED_TO)),
            (PointerButton::Left, ButtonState::Released, Some(MOVED_TO)),
            (PointerButton::Back, ButtonState::Pressed, Some(MOVED_TO)),
            (PointerButton::Back, ButtonState::Released, Some(MOVED_TO)),
        ],
        "{names:?}"
    );
    let (delta, position) = wheel.expect("the wheel scrolled: {names:?}");
    assert_eq!(delta, ScrollDelta::Lines { x: 0.0, y: 1.0 });
    assert_eq!(
        position,
        Some(MOVED_TO),
        "the screen coordinates a wheel message carries were converted"
    );
}

// **Held out of the ordinary sweep.** This test and
// `minimizing_a_captured_window_releases_the_clip` compare a clip rectangle
// the system applied against one this process computed, and both operands
// move underneath it when anything else is using the desktop. They were
// `#[ignore]`d after flakes on the `windows-latest` sweep, and briefly put back
// on 2026-10-23 on CI evidence (every run of the real-desktop job green, and a
// 20-round loop on a sweep runner). They came straight back out: un-ignored,
// they run in every developer's plain `cargo nextest run`, which clips and
// warps the cursor of the desktop being worked at, and one failed there the
// same day on a desktop in use. The `windows` job runs them on
// every push through `run-win32-e2e.ps1`'s `--run-ignored all`, so the sweep
// added nothing that job does not already gate. Deleting them was never the
// alternative: a process that keeps the cursor clipped after losing focus has
// taken the desktop hostage.
#[ignore = "clips and warps the real cursor; run-win32-e2e.ps1 runs it"]
#[test]
fn confining_the_pointer_clips_it_and_losing_focus_gives_the_desktop_back() {
    // The hazard that a compile cannot catch: a process that keeps the
    // cursor clipped after it stops being the foreground window has taken
    // the desktop hostage. The clip is read back from the *system*, because
    // that is the thing being claimed.
    //
    // What the clip is compared against is **not** the client rectangle,
    // and the difference is the runner's answer rather than a loosening.
    // `ClipCursor` intersects with the virtual screen before it applies: the
    // Windows runner's display is 1024×768, which is smaller than the
    // default 1280×720 window once the frame is added, so the clip came back
    // 12 px narrower on the right and the right edge was exactly the screen
    // width. Asserting the client rectangle asserts something the API does
    // not promise; asserting the intersection asserts what it does, and it
    // is the same clamp a game meets on a 1366×768 laptop.
    let mut shell = shell();
    let window = window(&mut shell);
    shell.pump(&mut |_| {});
    let hwnd = hwnd_of(&shell, window);
    let client = super::super::input::client_screen_rect(hwnd).expect("a live window has one");
    let clipped = client.intersect(virtual_screen());
    assert_ne!(clip_rect(), clipped, "nothing is clipped to start with");

    // The clip follows the focus, so the window has to have it. CI cannot
    // click on a window; the message is what a click would have produced,
    // and the foreground call is what makes `ClipCursor` allowed at all.
    focus_and_confirm(&mut shell, window, hwnd);

    shell
        .set_pointer_mode(window, PointerMode::Confined)
        .expect("POINTER_CONFINE is claimed");
    assert_eq!(clip_rect(), clipped, "the pointer is bounded by the window");

    // **Released synchronously**, inside the window procedure, without a
    // pump — one frame of a hostage desktop is one frame too many.
    send_focus(hwnd, false);
    assert_ne!(clip_rect(), clipped, "focus loss releases the clip");

    // And it comes back with the focus, because the request has not been
    // withdrawn.
    send_focus(hwnd, true);
    assert_eq!(clip_rect(), clipped);
    shell.pump(&mut |_| {});

    // The other order: a mode asked for while the window does **not** have
    // the keyboard gets no clip — the hostage rule does not care why the
    // focus is missing — and takes effect when the keyboard arrives, rather
    // than being lost.
    shell
        .set_pointer_mode(window, PointerMode::Free)
        .expect("start from nothing");
    send_focus(hwnd, false);
    shell.pump(&mut |_| {});
    shell
        .set_pointer_mode(window, PointerMode::Confined)
        .expect("asking is allowed whether or not it takes effect now");
    assert_ne!(
        clip_rect(),
        clipped,
        "an unfocused window does not get the pointer"
    );
    send_focus(hwnd, true);
    assert_eq!(
        clip_rect(),
        clipped,
        "and gets it when the keyboard arrives"
    );
    shell.pump(&mut |_| {});

    // Going back to free withdraws it for good.
    shell
        .set_pointer_mode(window, PointerMode::Free)
        .expect("free always works");
    assert_ne!(clip_rect(), clipped);
    send_focus(hwnd, true);
    assert_ne!(clip_rect(), clipped, "and focus does not resurrect it");
}

// **Held out of the ordinary sweep.** This test and
// `minimizing_a_captured_window_releases_the_clip` compare a clip rectangle
// the system applied against one this process computed, and both operands
// move underneath it when anything else is using the desktop. They were
// `#[ignore]`d after flakes on the `windows-latest` sweep, and briefly put back
// on 2026-10-23 on CI evidence (every run of the real-desktop job green, and a
// 20-round loop on a sweep runner). They came straight back out: un-ignored,
// they run in every developer's plain `cargo nextest run`, which clips and
// warps the cursor of the desktop being worked at, and one failed there the
// same day on a desktop in use. The `windows` job runs them on
// every push through `run-win32-e2e.ps1`'s `--run-ignored all`, so the sweep
// added nothing that job does not already gate. Deleting them was never the
// alternative: a process that keeps the cursor clipped after losing focus has
// taken the desktop hostage.
#[ignore = "clips and warps the real cursor; run-win32-e2e.ps1 runs it"]
#[test]
fn minimizing_a_captured_window_releases_the_clip() {
    // A minimized window is 0×0, and `client_screen_rect` maps both corners
    // of that through `ClientToScreen` to the *same* point — so a clip
    // re-applied from it pins the cursor there for the whole minimized
    // period. The window is minimized for real rather than handed a
    // synthetic `WM_SIZE(SIZE_MINIMIZED)`: the degenerate 0×0 client
    // rectangle only exists for an actually-iconic window.
    let mut shell = shell();
    let window = window(&mut shell);
    shell.pump(&mut |_| {});
    let hwnd = hwnd_of(&shell, window);

    focus_and_confirm(&mut shell, window, hwnd);

    shell
        .set_pointer_mode(window, PointerMode::Confined)
        .expect("POINTER_CONFINE is claimed");
    // **Read after the clip exists, never before it.** Both operands move:
    // the window can be repositioned by the desktop, and this runner
    // changes its display set mid-run — the same behaviour that made
    // `refresh_clip` refuse a degenerate refresh. A rectangle captured
    // before the call and compared after it turns any of that into a
    // failure of this assertion, which is about whether confining clips to
    // the client area at all.
    let clipped = confined_to_client(hwnd);
    assert_eq!(clip_rect(), clipped, "the pointer is bounded by the window");

    // SAFETY: this shell's own window; SW_MINIMIZE is a documented command.
    unsafe { ffi::ShowWindow(hwnd, value::SW_MINIMIZE) };
    shell.pump(&mut |_| {});
    let released = clip_rect();
    assert!(
        released.right > released.left && released.bottom > released.top,
        "a minimized captured window must not pin the cursor to a point: {released:?}"
    );
    assert_ne!(
        released, clipped,
        "the clip is released, not re-applied from the 0×0 client area"
    );

    // SAFETY: this shell's own window; SW_RESTORE is a documented command.
    unsafe { ffi::ShowWindow(hwnd, value::SW_RESTORE) };
    shell.pump(&mut |_| {});
    // **The keyboard has to come back before the clip can.** `refresh_clip`
    // applies to a captured window only while it is focused, and minimizing
    // took the focus away — so on a runner where something else grabs the
    // foreground in between, restore leaves the clip released and the
    // assertion below reports the *rectangle* being wrong when the real
    // answer is that nobody was focused. What this test is about is which
    // rectangle a restore re-clips from, not who ends up focused.
    focus_and_confirm(&mut shell, window, hwnd);
    // Recomputed, for the reason the confine above is: `clipped` describes
    // a desktop that may have moved since, and this assertion is about
    // which rectangle a restore clips from.
    let restored = confined_to_client(hwnd);
    // Recomputing costs the comparison its teeth if the window is somehow
    // still minimized, because then both sides are the 0×0 area and agree.
    // The defect this test exists for is a restore that clips from exactly
    // that, so the rectangle it compares against has to be a real one.
    assert!(
        restored.right > restored.left && restored.bottom > restored.top,
        "the window did not actually restore, so the comparison below \
             would pass on two degenerate rectangles: {restored:?}"
    );
    assert_eq!(
        clip_rect(),
        restored,
        "restore re-clips from the real client rectangle"
    );

    // Going back to free withdraws it for good.
    shell
        .set_pointer_mode(window, PointerMode::Free)
        .expect("free always works");
    assert_ne!(clip_rect(), clipped);
}

#[test]
#[ignore = "opens windows on the real desktop: run-win32-e2e.ps1 runs it"]
fn a_second_window_takes_the_pointer_capture_from_the_first() {
    // One cursor, so one clip. A shell with two windows must not leave the
    // first one reporting `Locked` while the second holds the clip.
    let mut shell = shell();
    let first = window(&mut shell);
    let second = shell
        .create_window(&WindowDesc {
            title: "crcbl P5C W2 — second",
            size: LogicalSize::new(640.0, 480.0),
            ..WindowDesc::default()
        })
        .expect("a second window");
    shell.pump(&mut |_| {});

    shell
        .set_pointer_mode(first, PointerMode::Locked)
        .expect("lock");
    shell
        .set_pointer_mode(second, PointerMode::Confined)
        .expect("confine");
    assert_eq!(
        shell.window_state(first).expect("live").pointer_mode,
        PointerMode::Free,
        "the first window no longer holds anything"
    );
    assert_eq!(
        shell.window_state(second).expect("live").pointer_mode,
        PointerMode::Confined
    );
}

#[test]
#[ignore = "opens windows on the real desktop: run-win32-e2e.ps1 runs it"]
fn hiding_the_cursor_is_balanced_however_many_times_it_is_asked_for() {
    // The `ShowCursor` reference-count bug, observed through the count
    // itself: two hides and one show leave the cursor invisible for the
    // rest of the process's life, with no error anywhere.
    let mut shell = shell();
    let window = window(&mut shell);
    shell.pump(&mut |_| {});
    let hwnd = hwnd_of(&shell, window);

    // **Focus first, and proved rather than assumed** — every count below
    // is a consequence of it, because `refresh_cursor_visibility` hides
    // only for a window that has the keyboard. See [`focus_and_confirm`].
    focus_and_confirm(&mut shell, window, hwnd);
    // **Read after the focus, not before it.** A count taken first is a
    // count from a different focus state, and the difference would be
    // charged to `set_cursor`.
    let baseline = cursor_display_count();

    shell.set_cursor(window, None).expect("hide");
    assert_eq!(cursor_display_count(), baseline - 1, "one hide is owed");
    shell.set_cursor(window, None).expect("hide again");
    assert_eq!(
        cursor_display_count(),
        baseline - 1,
        "asking twice must not owe two shows"
    );

    shell
        .set_cursor(window, Some(CursorIcon::Text))
        .expect("a shape reveals it again");
    assert_eq!(cursor_display_count(), baseline);
    shell
        .set_cursor(window, Some(CursorIcon::Crosshair))
        .expect("and another shape changes nothing about visibility");
    assert_eq!(cursor_display_count(), baseline);

    // Losing focus gives the cursor back, which is what stops a game in
    // mouselook leaving the desktop without a pointer.
    shell.set_cursor(window, None).expect("hide");
    assert_eq!(cursor_display_count(), baseline - 1);
    send_focus(hwnd, false);
    shell.pump(&mut |_| {});
    assert_eq!(cursor_display_count(), baseline, "focus loss reveals it");
}

#[test]
#[ignore = "opens windows on the real desktop: run-win32-e2e.ps1 runs it"]
fn a_cursor_shape_is_answered_from_the_window_procedure() {
    // `WM_SETCURSOR` is the only message allowed to set a shape, and the
    // system uses `DefWindowProc`'s answer — the class arrow — unless ours
    // says it handled it. Sending the message runs exactly the path a
    // mouse movement would.
    let mut shell = shell();
    let window = window(&mut shell);
    shell
        .set_cursor(window, Some(CursorIcon::Text))
        .expect("an I-beam is a stock Windows cursor");
    let hwnd = hwnd_of(&shell, window);

    // SAFETY: `WM_SETCURSOR` to this shell's own window. `wParam` is the
    // window under the cursor and `lParam` packs the hit-test code in its
    // low word and the triggering message in its high one.
    let handled = unsafe {
        ffi::SendMessageW(
            hwnd,
            msg::SET_CURSOR,
            hwnd as usize,
            value::HT_CLIENT as isize,
        )
    };
    assert_eq!(handled, 1, "the shape was applied, not the class cursor");

    // The frame is the system's: answering for it would replace the resize
    // arrows on the window border with an I-beam.
    const HT_BOTTOM_RIGHT: isize = 17;
    // SAFETY: as above, with the hit-test code for a corner of the frame.
    let frame = unsafe { ffi::SendMessageW(hwnd, msg::SET_CURSOR, hwnd as usize, HT_BOTTOM_RIGHT) };
    assert_ne!(frame, 1, "the non-client area is left to DefWindowProc");
}

// **The third test of this class, held out with the two above.**
// Windows refuses `SetCursorPos` from a process that is not in
// the foreground, so this test's real precondition is the foreground
// having taken — which nothing on a shared runner guarantees, and which
// `focus_and_confirm` now checks with the system before the warp. It failed
// on `5889a3c`, a commit that changed a JavaScript file and two markdown
// files, reading back exactly the client origin: the warp had not moved the
// pointer at all.
//
// What that flake bought was a real defect, now fixed: `warp_to_client`
// discarded `SetCursorPos`'s `BOOL`, so a warp that moved nothing returned
// success and the mismatch surfaced here as a coordinate off by precisely
// the offset asked for. It now returns `ShellError::Backend`, which is why
// the `expect` below is the assertion that fires first.
#[ignore = "clips and warps the real cursor; run-win32-e2e.ps1 runs it"]
#[test]
fn warping_the_pointer_moves_it_to_a_position_in_the_window() {
    // What `POINTER_WARP` claims, and the conversion it depends on: the
    // seam is in window pixels and `SetCursorPos` is in screen ones.
    let mut shell = shell();
    let window = window(&mut shell);
    shell.pump(&mut |_| {});
    let hwnd = hwnd_of(&shell, window);
    let client = super::super::input::client_screen_rect(hwnd).expect("a live window has one");
    focus_and_confirm(&mut shell, window, hwnd);

    shell
        .warp_pointer(window, PhysicalPoint::new(30.0, 20.0))
        .expect("POINTER_WARP is claimed");
    let mut point = super::super::super::ffi::Point::default();
    // SAFETY: `point` is a live, initialised `POINT` the call writes into.
    let read = unsafe { ffi::GetCursorPos(&raw mut point) };
    assert_ne!(read, 0, "a session with a desktop has a cursor position");
    assert_eq!(
        (point.x, point.y),
        (client.left + 30, client.top + 20),
        "the warp landed in screen space at the client offset asked for"
    );
}

/// Whether `hwnd` has an input context, which is what an input method needs
/// to compose in it.
fn has_input_context(hwnd: Handle) -> bool {
    // SAFETY: a live window of this test's shell, on its own thread; a context
    // taken is released once.
    unsafe {
        let context = ffi::ImmGetContext(hwnd);
        if !context.is_null() {
            ffi::ImmReleaseContext(hwnd, context);
        }
        !context.is_null()
    }
}

/// **A window has no input context until a text field asks for one**, and
/// loses it again when the field lets go.
#[test]
#[ignore = "opens windows on the real desktop: run-win32-e2e.ps1 runs it"]
fn a_window_has_no_input_context_until_a_field_asks_for_one() {
    let mut shell = shell();
    let window = shell
        .create_window(&WindowDesc::default())
        .expect("a window");
    let hwnd = hwnd_of(&shell, window);
    assert!(!has_input_context(hwnd), "off as it is created");
    shell
        .set_text_input(window, Some(TextPurpose::Normal))
        .expect("turn the input method on");
    assert!(has_input_context(hwnd), "the default context is back");
    shell
        .set_text_input(window, Some(TextPurpose::Password))
        .expect("a password field");
    assert!(
        !has_input_context(hwnd),
        "a password keeps the input method out"
    );
    shell
        .set_text_input(window, Some(TextPurpose::Normal))
        .expect("an ordinary field again");
    assert!(
        has_input_context(hwnd),
        "and an ordinary field lets it back"
    );
    shell
        .set_text_input(window, None)
        .expect("turn the input method off");
    assert!(!has_input_context(hwnd), "and gone again");
    shell.destroy_window(window).expect("destroy");
}
