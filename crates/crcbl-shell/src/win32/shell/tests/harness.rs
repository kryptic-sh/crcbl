//! Shared fixtures, synthetic message helpers, and assertions for the Win32
//! shell tests.

use core::time::Duration;

use super::super::super::ffi::{
    self,
    Handle,
    Rect,
    msg,
    value,
};
use super::super::Win32Shell;
use crate::{
    LogicalSize,
    Shell,
    WindowDesc,
    WindowId,
};

pub(super) fn window(shell: &mut Win32Shell) -> WindowId {
    shell
        .create_window(&WindowDesc {
            title: "crcbl P5C W2",
            ..WindowDesc::default()
        })
        .expect("creating a top-level window")
}

/// The `HWND`, for the messages only a user's mouse would otherwise send.
pub(super) fn hwnd_of(shell: &Win32Shell, window: WindowId) -> Handle {
    shell.window(window).expect("a live window").raw()
}

/// Sends a key message with the `lParam` the keyboard driver would build.
///
/// The whole of input is otherwise unreachable from CI, which has no
/// keyboard and no mouse. `SendMessageW` runs the real window procedure
/// against the real cached state, so everything below the driver — the scan
/// code table, the modifier snapshot, the layout lookup — is exercised.
pub(super) fn send_key(
    hwnd: Handle,
    message: u32,
    virtual_key: usize,
    scancode: isize,
    extended: bool,
    previous: bool,
) {
    let mut l_param = (scancode << 16) | 1;
    if extended {
        l_param |= 1 << 24;
    }
    if previous {
        l_param |= 1 << 30;
    }
    if message == msg::KEY_UP {
        // The transition bit, which is set on every release and which this
        // backend must not confuse with the previous-state bit beside it.
        l_param |= 1 << 31;
    }
    // SAFETY: a keyboard message to this shell's own window, with the
    // `wParam`/`lParam` encoding `winuser.h` documents for it.
    unsafe { ffi::SendMessageW(hwnd, message, virtual_key, l_param) };
}

/// Makes a window the foreground one.
///
/// `ClipCursor` and `SetCursorPos` are both restricted to the process that
/// owns the foreground window — the desktop's protection against exactly the
/// hostage-taking this backend is careful not to do — so a test that
/// exercises either has to arrange it. Only [`focus_and_confirm`] calls
/// it, because a grant is worth nothing until the system confirms it.
///
/// Returns whether `SetForegroundWindow` said it took. A refusal is not an
/// error Windows reports anywhere else: `ClipCursor` then does nothing and
/// still succeeds, so the refusal has to be read here or not at all.
///
/// The foreground lock grants `SetForegroundWindow` only to the process that
/// sent the last input event, so a run launched from a background shell was
/// refused every time. A zero mouse move injected by **this** process first
/// makes it that sender without moving the cursor; one injected by another
/// process (the `crcbl-e2e-win32-input` helper) credits that process instead.
/// EW measured it on 2026-11-02: plain calls refused 2 of 2, after the move
/// granted 3 of 3.
fn make_foreground(hwnd: Handle) -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        INPUT,
        INPUT_0,
        INPUT_MOUSE,
        MOUSEEVENTF_MOVE,
        MOUSEINPUT,
        SendInput,
    };
    let nudge = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dwFlags: MOUSEEVENTF_MOVE,
                ..MOUSEINPUT::default()
            },
        },
    };
    // SAFETY: one fully initialised `INPUT`, its size as `cbSize`. A refused
    // injection only leaves the grant below to be refused, which is read.
    unsafe { SendInput(&[nudge], size_of::<INPUT>() as i32) };
    // SAFETY: this shell's own window, from the thread that created it.
    unsafe { ffi::SetForegroundWindow(hwnd) != 0 }
}

/// Whether `hwnd` is the foreground window right now.
///
/// Asked of the system rather than of `WindowState::focused`, which any
/// `WM_SETFOCUS` sets — including the synthetic one [`send_focus`] sends.
fn is_foreground(hwnd: Handle) -> bool {
    // SAFETY: no arguments; the result is only compared, never used.
    core::ptr::eq(unsafe { ffi::GetForegroundWindow() }, hwnd)
}

/// Gives a window the keyboard and **confirms it kept it**.
///
/// [`send_focus`] delivers `WM_SETFOCUS` synchronously, so the message
/// itself always arrives. Holding the focus is the part that can fail: the
/// Windows runner is a real, non-idle desktop — `docs/ci.md` records
/// the unbidden messages that proved it — and anything on it may take the
/// foreground straight back. The theft arrives as a `WM_KILLFOCUS` that the *same* pump then
/// processes, so granting focus and pumping once can leave the window
/// unfocused with nothing said about why.
///
/// That is worth a helper rather than an inline retry because of what it
/// costs when it is missing: the cursor is hidden only for a focused
/// window, so a silently lost focus turns
/// `hiding_the_cursor_is_balanced_however_many_times_it_is_asked_for` into
/// `left: 0, right: -1` — a reference-count failure that is really a focus
/// failure, which is how it was read the first time it happened.
///
/// **`focused` alone cannot confirm anything**, because the synthetic
/// `WM_SETFOCUS` sets it whether or not the window is really in front. The
/// first version of this helper judged by that flag and so failed only
/// when a foreign `WM_KILLFOCUS` happened to land in the same pump — and
/// passed when `SetForegroundWindow` had been refused outright, leaving
/// `ClipCursor` to do nothing and a clip assertion further down to fail
/// with no mention of focus. So every attempt also asks the system: the
/// grant has to have been accepted, and the window still has to be the
/// foreground one after the pump, before and after the synthetic message.
/// The pump before judging drains the real activation traffic the grant
/// produced, so a steal already in flight is seen rather than raced.
///
/// # Panics
///
/// If the window will not keep the keyboard for long enough to ask it a
/// question, which is a runner that cannot host this test rather than a
/// backend that is wrong.
pub(super) fn focus_and_confirm(shell: &mut Win32Shell, window: WindowId, hwnd: Handle) {
    // Enough to outlast a transient steal without turning a genuinely
    // unfocusable window into a long hang.
    const ATTEMPTS: u32 = 8;
    // The first back-off, doubled per attempt up to `BACKOFF_DOUBLINGS`
    // times, so a sibling process that holds the foreground for a moment
    // gets that moment instead of eight grants inside it.
    const BACKOFF: Duration = Duration::from_millis(10);
    const BACKOFF_DOUBLINGS: u32 = 4;
    let mut granted = false;
    for attempt in 0..ATTEMPTS {
        granted = make_foreground(hwnd);
        shell.pump(&mut |_| {});
        if granted && is_foreground(hwnd) {
            send_focus(hwnd, true);
            shell.pump(&mut |_| {});
            if shell.window_state(window).expect("live").focused && is_foreground(hwnd) {
                return;
            }
        }
        std::thread::sleep(BACKOFF * (1 << attempt.min(BACKOFF_DOUBLINGS)));
    }
    // SAFETY: no arguments; read only to name the holder in the message.
    let foreground = unsafe { ffi::GetForegroundWindow() };
    panic!(
        "the window would not keep the keyboard over {ATTEMPTS} attempts, so nothing \
             below this can be asked about a focused window (last SetForegroundWindow \
             granted: {granted}; foreground window {foreground:?}, ours {hwnd:?})"
    );
}

/// Sends `WM_SETFOCUS` or `WM_KILLFOCUS`.
///
/// The clip and the cursor both follow the focus, and CI cannot click on a
/// window to give it one.
pub(super) fn send_focus(hwnd: Handle, focused: bool) {
    let message = if focused {
        msg::SET_FOCUS
    } else {
        msg::KILL_FOCUS
    };
    // SAFETY: a focus message to this shell's own window.
    unsafe { ffi::SendMessageW(hwnd, message, 0, 0) };
}

/// A panel descriptor on `monitor`, with everything else at its default.
pub(super) fn panel_desc<'a>(
    title: &'a str,
    size: LogicalSize,
    panel: crate::PanelDesc<'a>,
) -> WindowDesc<'a> {
    WindowDesc {
        title,
        size,
        role: crate::WindowRole::Panel(panel),
        ..WindowDesc::default()
    }
}

/// A window's styles and its rectangle on the desktop, as the system has them.
pub(super) fn styles_and_rect(hwnd: Handle) -> (u32, u32, Rect) {
    // SAFETY: reading this shell's own window's two style words.
    let (window_style, ex_style) = unsafe {
        (
            ffi::GetWindowLongPtrW(hwnd, value::GWL_STYLE) as u32,
            ffi::GetWindowLongPtrW(hwnd, value::GWL_EX_STYLE) as u32,
        )
    };
    let mut rect = Rect::default();
    // SAFETY: `rect` is a live `RECT` the call writes into.
    unsafe { ffi::GetWindowRect(hwnd, &raw mut rect) };
    (window_style, ex_style, rect)
}

/// A menu against a 100×20 button at (10, 10) of `parent`'s client area.
pub(super) fn menu_against(parent: WindowId, input: crate::PopupInput) -> crate::PopupDesc {
    crate::PopupDesc {
        parent,
        anchor: crate::LogicalRect::new(
            crate::LogicalPoint::new(10.0, 10.0),
            LogicalSize::new(100.0, 20.0),
        ),
        placement: crate::PopupPlacement::Below,
        input,
    }
}
