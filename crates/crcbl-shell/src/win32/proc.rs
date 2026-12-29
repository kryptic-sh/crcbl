//! The window procedure, and the state it reaches through `GWLP_USERDATA`.
//!
//! # How the procedure finds this shell
//!
//! A `WNDPROC` is a bare `extern "system"` function: the system calls it with
//! an `HWND` and nothing else, so a backend with per-window state has to attach
//! that state to the window. The standard mechanism, and the one used here, is
//! `GWLP_USERDATA` — a pointer-sized slot on every window — bootstrapped in
//! `WM_NCCREATE`, which carries the `lpParam` handed to `CreateWindowExW` and
//! is the **first** message a window ever receives that can.
//!
//! What the slot holds is one [`Shared`] for the whole shell, not one record
//! per window. Two reasons:
//!
//! * The procedure needs the event queue, which is shell-wide, far more often
//!   than it needs anything per-window.
//! * A per-window `Box` would have to be freed exactly once, from
//!   `WM_NCDESTROY`, on a path that also runs when `CreateWindowExW` fails
//!   halfway. One allocation with the shell's lifetime has no such path.
//!
//! The pointer is cleared in `WM_NCDESTROY`, which is the last message a window
//! receives. After that the `HWND` value may be handed to a *new* window by the
//! system, and a stale pointer left in the slot would be read by whatever ran
//! next.
//!
//! # What the procedure may and may not do
//!
//! It runs **inside** whatever the shell was doing — see [`events`](super::events)
//! — so it must not touch the shell. It may:
//!
//! * push a [`RawEvent`], which borrows a `RefCell` for the length of one
//!   `push`;
//! * read a window's cached [`Limits`], for the two messages the system
//!   demands an answer to *now*;
//! * answer those two messages by writing into the structure the system lent
//!   us.
//!
//! The `RefCell` borrows are the part that has to stay short. A shell method
//! holding one across a `SetWindowPos` would panic when the procedure it
//! synchronously invokes tried to take it — which is a real hazard rather than
//! a theoretical one, because every mode change does exactly that call. It is
//! why [`Shared`]'s methods each take and release a borrow rather than handing
//! one out.
//!
//! # The two messages that cannot wait for the pump
//!
//! Everything else this backend handles is *recorded* and answered later.
//! `WM_GETMINMAXINFO` and `WM_SIZING` cannot be: the system is asking a
//! question mid-drag and will use whatever is in the structure when the
//! procedure returns. Both are answered from numbers the shell precomputed —
//! see [`geometry`] — so the procedure does arithmetic and nothing else. That
//! is what makes the aspect lock
//! ([`ShellCaps::ASPECT_HINT_HONORED`](crate::ShellCaps::ASPECT_HINT_HONORED))
//! and the size constraints work *during* a drag rather than after it.
//!
//! # The four things input adds to that list
//!
//! Input mostly fits the record-and-answer-later shape, and four pieces of it
//! do not. Each is here because deferring it to the next
//! [`pump`](crate::Shell::pump) would be observably wrong, not merely late:
//!
//! 1. **`WM_SETCURSOR`.** The system asks which cursor to draw and uses
//!    `DefWindowProc`'s answer — the *class* cursor — if we do not give one.
//!    Answering next frame means answering after the arrow has already been
//!    drawn, on every mouse movement.
//! 2. **`SetCapture` on a button press.** A button released outside the window
//!    is delivered to whatever window is under the pointer unless the capture
//!    was taken *when the button went down*. Taking it a frame later is taking
//!    it after the drag has already escaped.
//! 3. **`TrackMouseEvent` on the derived enter.** Windows has no
//!    `WM_MOUSEENTER`; the leave notification has to be armed at the moment the
//!    pointer arrives, and the request is one-shot.
//! 4. **`ClipCursor(NULL)` on focus loss.** This is the one that is not a
//!    latency question at all. A process that keeps the cursor clipped after it
//!    stops being the foreground window has **taken the desktop hostage**: the
//!    user cannot reach the taskbar, another window, or the button that would
//!    close ours. Deferring it to the next pump makes the hostage-taking last
//!    exactly as long as the application's next frame takes — which, for the
//!    application that is about to hang, is forever. So the clip is released
//!    here, synchronously, before the procedure returns.
//!
//! The cursor's *visibility* deliberately does **not** join that list. It is
//! `ShowCursor`'s per-thread reference count, which only takes effect while the
//! pointer is over a window of this thread — so an un-hide that arrives a frame
//! late is an invisible cursor over our own window for one frame, and cannot
//! escape onto the desktop the way a clip can. It stays with the shell, where
//! the count has one owner. See [`pointer::Visibility`].

mod shared;

#[cfg(target_os = "windows")]
pub(super) use shared::{
    Commit,
    FileDrop,
    Limits,
    Preedit,
    Shape,
    Shared,
};

#[cfg(target_os = "windows")]
use core::ptr;

#[cfg(target_os = "windows")]
use crcbl_core::input::ButtonState;

#[cfg(target_os = "windows")]
use crate::PhysicalSize;

// What calls into the system here is gated to Windows. The handle key and the
// word arithmetic, like the state in `shared`, compile and are tested on every
// host. See [`geometry`](super::geometry) for why that matters.
#[cfg(target_os = "windows")]
use super::dnd;
#[cfg(any(target_os = "windows", doc))]
use super::events::RawEvent;
use super::ffi::Handle;
#[cfg(target_os = "windows")]
use super::ffi::{
    self,
    CreateStructW,
    Lparam,
    Lresult,
    MinMaxInfo,
    Point,
    Rect,
    Wparam,
    msg,
    value,
};
#[cfg(any(target_os = "windows", doc))]
use super::geometry;
#[cfg(target_os = "windows")]
use super::input::{
    self,
    RawReport,
};
#[cfg(target_os = "windows")]
use super::keys;
#[cfg(any(target_os = "windows", doc))]
use super::pointer;

/// An `HWND` as the integer the queue and the window pool match on.
///
/// Never converted back: the shell keeps the real handle, and a pointer
/// reconstructed from a queue entry could name a window that has since been
/// destroyed.
pub(super) fn key(hwnd: Handle) -> isize {
    hwnd as isize
}

/// The window holding the foreground, as a [`key`]; zero for none.
#[cfg(target_os = "windows")]
pub(super) fn foreground() -> isize {
    // SAFETY: no arguments; the handle is only turned into a key.
    key(unsafe { ffi::GetForegroundWindow() })
}

/// `LOWORD`.
const fn low_word(value: usize) -> u32 {
    (value & 0xFFFF) as u32
}

/// `HIWORD`.
const fn high_word(value: usize) -> u32 {
    ((value >> 16) & 0xFFFF) as u32
}

/// The window procedure for every window this backend creates.
///
/// # Safety
///
/// Called only by the system, for a window created by
/// [`window`](super::window)'s class. The `w_param`/`l_param` interpretation of
/// each message is the one `winuser.h` documents, and each is asserted in the
/// `SAFETY` comment where it is relied on.
#[cfg(target_os = "windows")]
pub(super) unsafe extern "system" fn window_proc(
    hwnd: Handle,
    message: u32,
    w_param: Wparam,
    l_param: Lparam,
) -> Lresult {
    // SAFETY: the default handler accepts every message for a live window, and
    // `hwnd` is live for the whole of this call — the system owns it and is
    // what called us.
    let default = || unsafe { ffi::DefWindowProcW(hwnd, message, w_param, l_param) };

    if message == msg::NC_CREATE {
        // SAFETY: for `WM_NCCREATE` the system documents `l_param` as a
        // pointer to the `CREATESTRUCTW` it built from the `CreateWindowExW`
        // arguments; it is valid for the duration of this message, and only
        // one field is read out of it.
        let shared = unsafe { (*(l_param as *const CreateStructW)).lp_create_params };
        // SAFETY: `hwnd` is this window and `GWLP_USERDATA` is a pointer-sized
        // slot the system reserves for the application on every window. The
        // value is a pointer to the shell's `Shared`, which outlives every
        // window it created.
        unsafe { ffi::SetWindowLongPtrW(hwnd, value::GWLP_USERDATA, shared as isize) };
        // `WM_NCCREATE` must reach the default handler: refusing it aborts the
        // creation, and swallowing it leaves the non-client area uninitialised.
        return default();
    }

    // SAFETY: reading back the slot written above. Zero until `WM_NCCREATE`
    // (`WM_GETMINMAXINFO` genuinely arrives before it) and zero again after
    // `WM_NCDESTROY`, both of which the null check below handles.
    let shared = unsafe { ffi::GetWindowLongPtrW(hwnd, value::GWLP_USERDATA) } as *const Shared;
    // SAFETY: non-null here means the pointer was stored by `create_window`
    // from an `Rc<Shared>` the shell owns and has not dropped — the shell
    // destroys every window before releasing it, and a destroyed window's slot
    // is cleared in `WM_NCDESTROY`. The reference does not escape this call.
    let Some(shared) = (unsafe { shared.as_ref() }) else {
        return default();
    };
    let window = key(hwnd);
    // The message's own time, not the time the queue is drained. A window
    // procedure is never handed its `MSG`, so this is the only way to reach it;
    // `TimeBase` widens the 32 bits and rebases them onto the engine's clock.
    //
    // SAFETY: `GetMessageTime` takes no arguments, reads no memory of ours and
    // answers for the message this thread is currently dispatching — which is
    // the one that called us.
    let millis = unsafe { ffi::GetMessageTime() } as u32;

    // Told before the message's own arm, which still runs: the shell only
    // reorders autohide appbars on the same edge, and nothing below depends on
    // that.
    if let Some(notice) = super::panel::owed_to_shell(message)
        && shared.is_appbar(window)
    {
        super::panel::tell_shell(hwnd, notice);
    }

    match message {
        msg::CLOSE | msg::DESTROY | msg::NC_DESTROY => lifecycle(shared, hwnd, window, message),
        msg::SIZE
        | msg::MOVE
        | msg::EXIT_SIZE_MOVE
        | msg::DPI_CHANGED
        | msg::GET_MIN_MAX_INFO
        | msg::SIZING => {
            // SAFETY: the arguments are the ones the system passed for this message.
            unsafe { size_and_move(shared, hwnd, window, message, w_param, l_param) }
        }
        msg::SET_FOCUS | msg::KILL_FOCUS | msg::ACTIVATE | msg::ACTIVATE_APP => {
            focus(shared, hwnd, window, message)
        }
        msg::KEY_DOWN
        | msg::KEY_UP
        | msg::SYS_KEY_DOWN
        | msg::SYS_KEY_UP
        | msg::SYS_COMMAND
        | msg::CHAR
        | msg::IME_SET_CONTEXT
        | msg::IME_START_COMPOSITION
        | msg::IME_COMPOSITION
        | msg::IME_END_COMPOSITION => {
            keys_and_ime(shared, hwnd, window, message, w_param, l_param, millis)
        }
        msg::MOUSE_MOVE
        | msg::MOUSE_LEAVE
        | msg::L_BUTTON_DOWN
        | msg::L_BUTTON_UP
        | msg::R_BUTTON_DOWN
        | msg::R_BUTTON_UP
        | msg::M_BUTTON_DOWN
        | msg::M_BUTTON_UP
        | msg::X_BUTTON_DOWN
        | msg::X_BUTTON_UP
        | msg::CAPTURE_CHANGED
        | msg::MOUSE_WHEEL
        | msg::MOUSE_H_WHEEL
        | msg::SET_CURSOR
        | msg::NC_HIT_TEST => mouse(shared, hwnd, window, message, w_param, l_param, millis),
        msg::POINTER_DOWN
        | msg::POINTER_UPDATE
        | msg::POINTER_UP
        | msg::POINTER_CAPTURE_CHANGED => {
            touch(shared, hwnd, window, message, w_param, l_param, millis)
        }
        msg::INPUT | msg::INPUT_DEVICE_CHANGE => {
            // SAFETY: the arguments are the ones the system passed for this message.
            unsafe { raw(shared, window, message, w_param, l_param, millis) }
        }
        #[cfg(feature = "accesskit")]
        msg::GET_OBJECT => {
            // SAFETY: the arguments are the ones the system passed for this message.
            unsafe { other(shared, window, message, w_param, l_param, millis) }
        }
        msg::DROP_FILES | msg::DISPLAY_CHANGE | msg::SETTING_CHANGE | msg::APP_BAR => {
            // SAFETY: the arguments are the ones the system passed for this message.
            // This is the one call for it, and the `HDROP` of a `WM_DROPFILES`,
            // which the call finishes, is not used again here.
            unsafe { other(shared, window, message, w_param, l_param, millis) }
        }
        _ => None,
    }
    .unwrap_or_else(default)
}

/// Handles window-teardown messages; `None` forwards to `DefWindowProcW`.
#[cfg(target_os = "windows")]
fn lifecycle(shared: &Shared, hwnd: Handle, window: isize, message: u32) -> Option<Lresult> {
    match message {
        // Intercepted, never forwarded: `DefWindowProc`'s answer to `WM_CLOSE`
        // is `DestroyWindow`, and the whole point of
        // [`CloseReply`](crate::CloseReply) is that the application gets to say
        // no. Answering `Some(0)` rather than `None` here is the difference
        // between a save prompt and a lost document.
        msg::CLOSE => {
            shared.push(RawEvent::CloseRequested { hwnd: window });
            Some(0)
        }

        msg::DESTROY => {
            shared.push(RawEvent::Destroyed { hwnd: window });
            Some(0)
        }

        msg::NC_DESTROY => {
            // The clip outlives the window that asked for it unless somebody
            // takes it back, and a window being destroyed is the one moment
            // nothing else will.
            if shared.clipped() == window {
                input::release_clip();
            }
            shared.forget(window);
            // The last message this window will ever receive, and the last
            // moment the slot is ours: the `HWND` value can be reused
            // afterwards, and a stale `Shared` pointer left behind would be
            // read by whatever window inherits it.
            //
            // SAFETY: as the write in `WM_NCCREATE`; the window is still live
            // for the duration of this message.
            unsafe { ffi::SetWindowLongPtrW(hwnd, value::GWLP_USERDATA, 0) };
            None
        }

        _ => None,
    }
}

/// Handles size, move, DPI, and constraint messages; `None` forwards to
/// `DefWindowProcW`.
///
/// # Safety
///
/// `message`, `w_param` and `l_param` must be the ones the system passed to
/// [`window_proc`] for the message it is processing now.
#[cfg(target_os = "windows")]
unsafe fn size_and_move(
    shared: &Shared,
    hwnd: Handle,
    window: isize,
    message: u32,
    w_param: Wparam,
    l_param: Lparam,
) -> Option<Lresult> {
    match message {
        msg::SIZE => {
            if w_param == value::SIZE_MINIMIZED {
                // A minimized window reports 0×0, which is a visibility change
                // wearing a resize's clothes. See the module docs.
                shared.push(RawEvent::Minimized { hwnd: window });
                // **No reclip here.** `client_screen_rect` of an iconic window
                // maps both corners of the 0×0 client area to the same point,
                // and re-applying that pins the cursor for the whole minimized
                // period — the desktop-hostage invariant this module exists to
                // keep. The recorded target survives, so the first `WM_SIZE`
                // after restore re-clips from the real rectangle.
                if shared.clipped() == window {
                    input::release_clip();
                }
            } else {
                shared.push(RawEvent::Resized {
                    hwnd: window,
                    // `l_param` carries the **client** area, which is exactly
                    // what the seam means by a window's size, so there is no
                    // frame to subtract here.
                    size: PhysicalSize::new(
                        low_word(l_param as usize),
                        high_word(l_param as usize),
                    ),
                });
                // A clip is a screen rectangle built from a client rectangle
                // that has just changed shape.
                input::reclip(shared, hwnd, window);
            }
            Some(0)
        }

        // Nothing is recorded — the seam has no "the window moved" event — and
        // the clip still has to follow, because it was computed in screen
        // coordinates from a window that is no longer there.
        msg::MOVE => {
            input::reclip(shared, hwnd, window);
            Some(0)
        }

        // The modal drag loop ran our procedure for every intermediate position
        // and returned here. Re-establishing once at the end is not redundant
        // with the `WM_MOVE`/`WM_SIZE` arms above: a drag that the user cancels
        // with Escape ends with neither.
        msg::EXIT_SIZE_MOVE => {
            input::reclip(shared, hwnd, window);
            None
        }

        msg::DPI_CHANGED => {
            // SAFETY: for `WM_DPICHANGED` the system documents `l_param` as a
            // pointer to the `RECT` it suggests the window move to; it is
            // valid for the duration of this message and is only read.
            let suggested = unsafe { *(l_param as *const Rect) };
            // Applying the suggestion is not optional in the per-monitor-v2
            // contract: a window that ignores it stays at its old pixel size on
            // a monitor at a different scale, which is the "everything is tiny
            // on the second screen" bug. The `WM_SIZE` this produces is what
            // reports the new size.
            //
            // SAFETY: moving this shell's own window, with a null insert-after
            // that `SWP_NO_Z_ORDER` makes unused.
            unsafe {
                ffi::SetWindowPos(
                    hwnd,
                    ptr::null_mut(),
                    suggested.left,
                    suggested.top,
                    suggested.width(),
                    suggested.height(),
                    value::SWP_NO_Z_ORDER | value::SWP_NO_ACTIVATE,
                );
            }
            shared.push(RawEvent::DpiChanged {
                hwnd: window,
                // Both halves of `w_param` carry a DPI and Windows has never
                // produced an anisotropic one; the X half is what
                // `GetDpiForWindow` would answer.
                dpi: low_word(w_param),
            });
            Some(0)
        }

        msg::GET_MIN_MAX_INFO => {
            let limits = shared.limits_for(window)?;
            // SAFETY: for `WM_GETMINMAXINFO` the system documents `l_param` as
            // a pointer to a `MINMAXINFO` it has already filled with defaults
            // and expects to be written through; it is valid for the duration
            // of this message.
            let info = unsafe { &mut *(l_param as *mut MinMaxInfo) };
            if let Some(min) = limits.track.min {
                info.pt_min_track_size = min;
            }
            if let Some(max) = limits.track.max {
                info.pt_max_track_size = max;
            }
            // `pt_max_size` is deliberately untouched — a constraint bounds a
            // *drag*, and a maximize button that produced a window smaller than
            // the monitor would be a different feature.
            Some(0)
        }

        msg::SIZING => {
            let limits = shared.limits_for(window)?;
            let aspect = limits.aspect?;
            // SAFETY: for `WM_SIZING` the system documents `l_param` as a
            // pointer to the `RECT` it is about to apply, and rewriting it is
            // the documented way to constrain an interactive resize. Valid for
            // the duration of this message.
            let rect = unsafe { &mut *(l_param as *mut Rect) };
            *rect = geometry::adjust_sizing_rect(*rect, w_param, aspect, limits.frame);
            // `TRUE`: the rectangle was changed.
            Some(1)
        }

        _ => None,
    }
}

/// Handles focus and activation messages; `None` forwards to `DefWindowProcW`.
#[cfg(target_os = "windows")]
fn focus(shared: &Shared, hwnd: Handle, window: isize, message: u32) -> Option<Lresult> {
    match message {
        msg::SET_FOCUS => shared.keyboard.set(window),
        msg::KILL_FOCUS if shared.keyboard.get() == window => shared.keyboard.set(0),
        _ => {}
    }
    let (lost, gained) = shared.sync_focus(foreground());
    // **Not deferred to the pump.** A window that keeps the cursor
    // clipped after it stops being the foreground window has taken the
    // desktop hostage; see the module docs for why one frame of that is
    // one frame too many. The recorded target survives, so focus coming
    // back restores the clip the caller asked for. A clip regained by
    // another window than this one is the pump's `refresh_clip`.
    let clipped = shared.clipped();
    if clipped != 0 && lost == Some(clipped) {
        input::release_clip();
    }
    if clipped == window && gained == Some(window) {
        input::apply_clip(hwnd);
    }
    // Activation is the default handler's to finish: it is what moves
    // the focus into an activated window.
    if matches!(message, msg::ACTIVATE | msg::ACTIVATE_APP) {
        return None;
    }
    Some(0)
}

/// Handles keyboard, text, and IME messages; `None` forwards to
/// `DefWindowProcW`.
#[cfg(target_os = "windows")]
fn keys_and_ime(
    shared: &Shared,
    hwnd: Handle,
    window: isize,
    message: u32,
    w_param: Wparam,
    l_param: Lparam,
    millis: u32,
) -> Option<Lresult> {
    match message {
        msg::KEY_DOWN | msg::KEY_UP | msg::SYS_KEY_DOWN | msg::SYS_KEY_UP => {
            let pressed = message == msg::KEY_DOWN || message == msg::SYS_KEY_DOWN;
            shared.push(RawEvent::Key {
                hwnd: window,
                scancode: keys::scancode(l_param),
                virtual_key: low_word(w_param) as u16,
                state: ButtonState::from_pressed(pressed),
                // Bit 30 is meaningful only on the way down; on a release it is
                // always set, and reading it there reports every release as a
                // repeat.
                repeat: pressed && keys::was_already_down(l_param),
                modifiers: input::modifiers_now(),
                millis,
            });
            if message == msg::SYS_KEY_DOWN || message == msg::SYS_KEY_UP {
                // The `WM_SYS*` pair **must** reach the default handler. It is
                // what turns Alt+F4 into the `WM_CLOSE` this backend intercepts
                // into a close *request*, and what opens the window menu on
                // Alt+Space. Swallowing them silently removes the platform's own
                // keyboard contract from every Crucible window.
                None
            } else {
                Some(0)
            }
        }

        // **A bare Alt or F10 must not open the window menu.** Forwarding the
        // `WM_SYS*` keys above is what makes `DefWindowProc` answer the release
        // of an Alt pressed on its own with `SC_KEYMENU` and an `lParam` of
        // zero, and letting that through enters the system's modal menu loop:
        // every key after it goes to the menu until Alt is tapped again, so a
        // player who brushes Alt loses the keyboard. Only that one form is
        // answered here — Alt+Space carries its character in `lParam` and still
        // opens the menu, and Alt+F4 arrives as `SC_CLOSE` — which is what SDL
        // and GLFW do for the same reason.
        msg::SYS_COMMAND => {
            if w_param & value::SC_COMMAND_MASK == value::SC_KEY_MENU && l_param == 0 {
                return Some(0);
            }
            None
        }

        // Text, which is not the same thing as a keystroke — see
        // [`TextCommit`](crate::ShellEvent::TextCommit). `WM_SYSCHAR` is
        // deliberately absent: Alt+E is a menu accelerator, not the letter E.
        msg::CHAR => {
            shared.push(RawEvent::Char {
                hwnd: window,
                unit: low_word(w_param) as u16,
                millis,
            });
            Some(0)
        }

        // The input method's half of text. The field draws its own pre-edit, so
        // the input method's composition window must not show the reading a
        // second time beside it. Clearing `ISC_SHOWUICOMPOSITIONWINDOW` in
        // `WM_IME_SETCONTEXT` is not enough on its own: with the Microsoft
        // Japanese IME through the TSF bridge, passing `WM_IME_STARTCOMPOSITION`
        // and `WM_IME_COMPOSITION` to the default handler put up an
        // `MSCTFIME Composition` window anyway (pikr, on 0.8.1). So neither of
        // those reaches it, and the committed result is read here instead of
        // from the `WM_IME_CHAR` and `WM_CHAR` the default handler would have
        // made of it. Candidate lists come through `WM_IME_NOTIFY`, which still
        // reaches it, and so does the end of the composition.
        msg::IME_SET_CONTEXT => {
            let l_param = keys::without_composition_window(l_param);
            // SAFETY: as `default` in `window_proc`, with only the flags
            // changed.
            Some(unsafe { ffi::DefWindowProcW(hwnd, message, w_param, l_param) })
        }
        msg::IME_START_COMPOSITION => {
            // An input method is free to forget a placement between
            // compositions, so the caret area is restated at every start.
            if let Some(area) = shared.input_area_for(window) {
                input::place_ime(hwnd, Some(area));
            }
            Some(0)
        }
        msg::IME_COMPOSITION => {
            // `lParam` names what changed. A result is the commit, recorded
            // whole: one `TextCommit` for the phrase, not one per character as
            // the default handler's `WM_CHAR`s would give. It goes first,
            // because one message can also carry the next composition, and
            // the committed part comes first in the text. Only a changed
            // composition string is a pre-edit.
            if keys::composition_committed(l_param) {
                shared.push_commit(Commit {
                    hwnd: window,
                    units: input::composition_result(hwnd),
                });
                shared.push(RawEvent::Commit {
                    hwnd: window,
                    millis,
                });
            }
            if keys::composition_changed(l_param) {
                let (units, cursor) = input::composition(hwnd);
                shared.push_preedit(Preedit {
                    hwnd: window,
                    units,
                    cursor,
                });
                shared.push(RawEvent::Preedit {
                    hwnd: window,
                    millis,
                });
            }
            Some(0)
        }
        msg::IME_END_COMPOSITION => {
            shared.push_preedit(Preedit {
                hwnd: window,
                units: Vec::new(),
                cursor: None,
            });
            shared.push(RawEvent::Preedit {
                hwnd: window,
                millis,
            });
            None
        }

        _ => None,
    }
}

/// Handles mouse, wheel, cursor, capture, and hit-test messages; `None`
/// forwards to `DefWindowProcW`.
#[cfg(target_os = "windows")]
fn mouse(
    shared: &Shared,
    hwnd: Handle,
    window: isize,
    message: u32,
    w_param: Wparam,
    l_param: Lparam,
    millis: u32,
) -> Option<Lresult> {
    match message {
        msg::MOUSE_MOVE => {
            let (x, y) = pointer::point(l_param);
            if shared.enter(window, x, y, millis) {
                // Which window a movement arrived in, at trace: the crossings
                // between this thread's windows are what a stuck leave turns
                // on, and nothing else records them.
                crcbl_core::log::trace!("win32: pointer arrived in {window:#x} at ({x}, {y})");
                // There is no `WM_MOUSEENTER`. The arrival is derived from the
                // first movement after a leave, and the leave has to be asked
                // for — `TrackMouseEvent` is one-shot, so this is also where it
                // is re-armed.
                input::track_leave(hwnd);
            }
            shared.push(RawEvent::PointerMotion {
                hwnd: window,
                x,
                y,
                millis,
            });
            Some(0)
        }

        msg::MOUSE_LEAVE => {
            let current = shared.leave(window);
            // A stale leave is dropped without an event, so this is the only
            // record that it came at all.
            crcbl_core::log::trace!(
                "win32: WM_MOUSELEAVE for {window:#x} ({})",
                if current {
                    "reported"
                } else {
                    "stale, dropped"
                }
            );
            if current {
                shared.push(RawEvent::PointerFocus {
                    hwnd: window,
                    entered: false,
                    x: 0,
                    y: 0,
                    millis,
                });
            }
            Some(0)
        }

        msg::L_BUTTON_DOWN
        | msg::L_BUTTON_UP
        | msg::R_BUTTON_DOWN
        | msg::R_BUTTON_UP
        | msg::M_BUTTON_DOWN
        | msg::M_BUTTON_UP
        | msg::X_BUTTON_DOWN
        | msg::X_BUTTON_UP => {
            let (button, state) = pointer::button(message, w_param)?;
            let (x, y) = pointer::point(l_param);
            let bit = pointer::button_bit(button);
            // The capture, taken on the first button down and given back on the
            // last button up. Without it a drag that leaves the window is
            // delivered to whatever is under the pointer, so the release never
            // arrives here and the button stays down forever from the
            // consumer's point of view.
            if state.is_pressed() {
                if shared.press(window, bit) {
                    // SAFETY: this shell's own window, on the thread that owns
                    // it — a window procedure runs on that thread by
                    // construction. `SetCapture` sends `WM_CAPTURECHANGED` to
                    // whoever held it, which this procedure handles below.
                    unsafe { ffi::SetCapture(hwnd) };
                }
            } else if shared.release(window, bit) {
                // SAFETY: releasing a capture this thread holds; a no-op when
                // it does not.
                unsafe { ffi::ReleaseCapture() };
            }
            shared.push(RawEvent::Button {
                hwnd: window,
                button,
                state,
                x,
                y,
                modifiers: input::modifiers_now(),
                millis,
            });
            if message == msg::X_BUTTON_DOWN || message == msg::X_BUTTON_UP {
                // The two `WM_XBUTTON*` messages are the only mouse messages
                // documented to want `TRUE` rather than zero.
                Some(1)
            } else {
                Some(0)
            }
        }

        // Somebody else took the mouse. Our mask has to be cleared or the next
        // release tries to give back a capture we no longer hold.
        //
        // `l_param` is the window *gaining* it, and the check is not
        // decoration: `SetCapture` sends this to the window losing the capture,
        // and our own call above is what sends it. Clearing unconditionally
        // would wipe the mask one line after the press that set it, and the
        // matching release would then never give the capture back.
        msg::CAPTURE_CHANGED => {
            if l_param != hwnd as Lparam {
                shared.capture_lost();
            }
            None
        }

        msg::MOUSE_WHEEL | msg::MOUSE_H_WHEEL => {
            // **The one pair that carries screen coordinates.** Every other
            // mouse message is in client space; reading these the same way puts
            // a scroll at a position off the bottom-right of the window on any
            // window that is not at the desktop origin.
            let (x, y) = pointer::point(l_param);
            let mut position = Point { x, y };
            // SAFETY: `position` is a live, initialised `POINT` the call
            // converts in place, and `hwnd` is a live window of this shell.
            unsafe { ffi::ScreenToClient(hwnd, &raw mut position) };
            shared.push(RawEvent::Wheel {
                hwnd: window,
                horizontal: message == msg::MOUSE_H_WHEEL,
                ticks: high_word(w_param) as u16 as i16,
                x: position.x,
                y: position.y,
                modifiers: input::modifiers_now(),
                millis,
            });
            Some(0)
        }

        msg::SET_CURSOR => {
            // Only over the drawable area. Every other hit-test code names a
            // piece of the frame the system owns a cursor for, and answering
            // for those replaces the resize arrows with ours.
            if low_word(l_param as usize) != value::HT_CLIENT {
                return None;
            }
            // Nothing was asked for, so the class cursor is right and
            // `DefWindowProc` is what sets it.
            let cursor = shared.shape_for(window)?;
            // SAFETY: `cursor` is a stock cursor handle from `LoadCursorW`,
            // owned by the system and valid for the process's lifetime.
            unsafe { ffi::SetCursor(cursor) };
            // `TRUE`: the cursor was set, so `DefWindowProc` must not overwrite
            // it with the class one on the next mouse movement.
            Some(1)
        }

        // A tooltip the pointer passes through to the bar beneath it, which
        // `HTTRANSPARENT` does for a window on the same thread — and a popup's
        // parent always is.
        msg::NC_HIT_TEST if shared.passthrough.borrow().contains(&window) => {
            Some(value::HT_TRANSPARENT)
        }

        _ => None,
    }
}

/// Handles `WM_POINTER*` touch messages; `None` forwards to `DefWindowProcW`.
#[cfg(target_os = "windows")]
fn touch(
    shared: &Shared,
    hwnd: Handle,
    window: isize,
    message: u32,
    w_param: Wparam,
    l_param: Lparam,
    millis: u32,
) -> Option<Lresult> {
    match message {
        msg::POINTER_DOWN
        | msg::POINTER_UPDATE
        | msg::POINTER_UP
        | msg::POINTER_CAPTURE_CHANGED => {
            // The default handler is what turns the primary contact into the
            // mouse messages every pointer binding reads, which
            // `ShellEvent::Touch` makes an obligation on a backend that reports
            // touch — so everything but a secondary finger goes to it, recorded
            // or not.
            let (pointer_id, phase) = pointer::touch(message, w_param)?;
            let position = if message == msg::POINTER_CAPTURE_CHANGED {
                // Carries no position, and the pointer's kind may no longer be
                // answerable. Recorded for any pointer: the shell keeps only the
                // ids it is tracking as contacts.
                None
            } else {
                let mut kind = 0;
                // SAFETY: `pointer_id` is the id this message is about, live for
                // the duration of the message, and `kind` is a live `u32` the
                // call writes into.
                let known = unsafe { ffi::GetPointerType(pointer_id, &raw mut kind) } != 0;
                if !known || kind != value::PT_TOUCH {
                    return None;
                }
                // Screen coordinates, as on the wheel pair.
                let (x, y) = pointer::point(l_param);
                let mut position = Point { x, y };
                // SAFETY: `position` is a live, initialised `POINT` converted in
                // place, and `hwnd` is a live window of this shell.
                unsafe { ffi::ScreenToClient(hwnd, &raw mut position) };
                Some((position.x, position.y))
            };
            shared.push(RawEvent::Touch {
                hwnd: window,
                pointer_id,
                phase,
                position,
                millis,
            });
            if position.is_some() && !pointer::is_primary(w_param) {
                // **A secondary finger is handled here and never reaches the
                // default handler.** Given two fingers, `DefWindowProc`'s legacy
                // promotion recognizes a pinch and synthesizes a Ctrl press for
                // the Ctrl+wheel that means "zoom" to an old application — a key
                // nobody pressed, arriving on whatever the game bound to Ctrl —
                // and withholds the first finger's click. The seam says a
                // secondary contact has no pointer events at all; answering it
                // here is how that stays true. Measured, not assumed: see
                // `win32_e2e`'s two-finger test.
                return Some(0);
            }
            None
        }

        _ => None,
    }
}

/// Handles raw-input messages; `None` forwards to `DefWindowProcW`.
///
/// # Safety
///
/// `message`, `w_param` and `l_param` must be the ones the system passed to
/// [`window_proc`] for the message it is processing now.
#[cfg(target_os = "windows")]
unsafe fn raw(
    shared: &Shared,
    window: isize,
    message: u32,
    w_param: Wparam,
    l_param: Lparam,
    millis: u32,
) -> Option<Lresult> {
    match message {
        msg::INPUT => {
            // SAFETY: for `WM_INPUT` the system documents `l_param` as an
            // `HRAWINPUT` handle valid for the duration of this message, which
            // is exactly what `GetRawInputData` takes.
            match unsafe { input::read_raw(l_param) } {
                Some(RawReport::Mouse { device, mouse }) => shared.push(RawEvent::RawMotion {
                    hwnd: window,
                    device: device as isize,
                    flags: mouse.us_flags,
                    // The low half of the button word is `usButtonFlags`.
                    buttons: low_word(mouse.ul_buttons as usize) as u16,
                    x: mouse.l_last_x,
                    y: mouse.l_last_y,
                    millis,
                }),
                Some(RawReport::Keyboard { device, keyboard }) => {
                    shared.push(RawEvent::RawKey {
                        hwnd: window,
                        device: device as isize,
                        make_code: keyboard.make_code,
                        flags: keyboard.flags,
                        millis,
                    });
                }
                None => {}
            }
            // `WM_INPUT` must reach the default handler even when it was read:
            // that is what releases the report's buffer.
            None
        }

        // Only the removal matters: an arriving device is named by its first
        // report. Forwarded because the default handler owns the rest.
        msg::INPUT_DEVICE_CHANGE => {
            if w_param == value::GIDC_REMOVAL {
                shared.push(RawEvent::DeviceRemoved { device: l_param });
            }
            None
        }

        _ => None,
    }
}

/// Handles accessibility, file-drop, display, setting-change, and appbar
/// messages; `None` forwards to `DefWindowProcW`.
///
/// # Safety
///
/// `message`, `w_param` and `l_param` must be the ones the system passed to
/// [`window_proc`] for the message it is processing now. For `WM_DROPFILES`
/// this finishes the `HDROP` in `w_param`: call it once per message, and do not
/// use the handle afterwards.
#[cfg(target_os = "windows")]
unsafe fn other(
    shared: &Shared,
    window: isize,
    message: u32,
    w_param: Wparam,
    l_param: Lparam,
    millis: u32,
) -> Option<Lresult> {
    match message {
        // A UI Automation client asking for the window's provider. Answered
        // here, because the answer is the return value; the first time it is
        // asked is the reader arriving, which the program hears from the pump
        // and answers by sending a tree. See [`access`](super::access).
        #[cfg(feature = "accesskit")]
        msg::GET_OBJECT => {
            let answer = shared.access().get_object(window, w_param, l_param);
            if answer.activated {
                shared.push(RawEvent::AccessibilityActivated { hwnd: window });
            }
            answer.lresult
        }

        // The one message whose payload cannot wait for the pump: the `HDROP`
        // is live for the length of this call and is owed a `DragFinish`. The
        // paths therefore come out here and go on the shared drop queue, and
        // the event pushed after them is the marker that claims them. See
        // [`dnd`](super::dnd).
        msg::DROP_FILES => {
            // SAFETY: for `WM_DROPFILES` the system documents `w_param` as the
            // `HDROP` for this drop, valid until it is finished — which
            // `take_drop` does, exactly once, before returning.
            let (paths, point) = unsafe { dnd::take_drop(w_param as Handle) };
            shared.push_drop(FileDrop {
                hwnd: window,
                paths,
                x: point.x,
                y: point.y,
            });
            shared.push(RawEvent::FilesDropped {
                hwnd: window,
                millis,
            });
            Some(0)
        }

        // Sent to every top-level window, so a two-window shell sees it twice
        // for one cable; `enqueue` collapses that. Forwarded as well, because
        // the default handler does bookkeeping of its own.
        msg::DISPLAY_CHANGE => {
            shared.push(RawEvent::MonitorsChanged);
            None
        }

        // A work area is part of a monitor's description, and a panel placed
        // in one has to move with it: the taskbar moved, or an appbar came or
        // went. Every other parameter is somebody else's.
        msg::SETTING_CHANGE => {
            if w_param == value::SPI_SET_WORK_AREA {
                shared.push(RawEvent::MonitorsChanged);
            }
            None
        }

        // The shell's notification to an appbar, registered by
        // `register_appbar`. Recorded, because answering it moves the window,
        // which re-enters this procedure.
        msg::APP_BAR => {
            shared.push(RawEvent::AppBar {
                hwnd: window,
                notification: w_param as u32,
                param: l_param,
            });
            Some(0)
        }

        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_is_keyed_by_its_handle_and_a_null_one_is_zero() {
        // The queue matches on this, so it has to be the handle and nothing
        // derived from it. Null is what an `HWND` field holds before a window
        // exists, and it must not collide with a real window — no window has
        // handle zero.
        assert_eq!(key(core::ptr::null_mut()), 0);
        assert_eq!(key(0x1234 as Handle), 0x1234);
    }

    #[test]
    fn a_words_halves_are_the_client_width_and_height() {
        // `WM_SIZE` packs both into one `LPARAM`, and reading them the wrong
        // way round produces a window that is exactly as tall as it is wide.
        let packed = (720usize << 16) | 1280usize;
        assert_eq!(low_word(packed), 1280);
        assert_eq!(high_word(packed), 720);
        // A 4K width is still inside 16 bits; the ceiling is 65535, which no
        // client area reaches.
        assert_eq!(low_word(3840), 3840);
        assert_eq!(high_word(0xFFFF_FFFF), 0xFFFF);
    }
}
