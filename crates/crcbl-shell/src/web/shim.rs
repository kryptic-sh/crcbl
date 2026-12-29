//! The JS→wasm ABI.
//!
//! `#[unsafe(no_mangle)]` only on `wasm32`: these symbols exist for a browser to
//! call, and exporting `__crcbl_web_*` from every native binary that links the
//! engine — which an unconditional `no_mangle` did — is namespace pollution for
//! a shim that cannot be there.

use super::{
    CANVAS,
    KEY_SCRATCH,
    KEY_SCRATCH_CAPACITY,
    PhysicalPoint,
    PhysicalSize,
    ShellEvent,
    event_time,
    key_code_of,
    keysym_of,
    queue_for,
    scancode_of,
    text_of,
    with_bridge,
};
use crcbl_core::input::{
    ButtonState,
    ContactId,
    DeviceId,
    Modifiers,
    PointerButton,
    ScrollDelta,
    TouchPhase,
};

/// `event.ctrlKey`.
pub const STATE_CTRL: u32 = 1 << 0;
/// `event.shiftKey`.
pub const STATE_SHIFT: u32 = 1 << 1;
/// `event.altKey`.
pub const STATE_ALT: u32 = 1 << 2;
/// `event.metaKey`.
pub const STATE_SUPER: u32 = 1 << 3;
/// The positive edge: a key or button went **down**, the pointer
/// **entered**, the canvas gained focus.
pub const STATE_EDGE: u32 = 1 << 4;
/// `KeyboardEvent.repeat`.
pub const STATE_REPEAT: u32 = 1 << 5;
/// `KeyboardEvent.getModifierState("AltGraph")`: the key was pressed through
/// `AltGr`, which Windows and X11 also report as `Ctrl`+`Alt`.
pub const STATE_ALT_GRAPH: u32 = 1 << 6;

/// A contact landed: a touch `pointerdown`.
///
/// The four phases are a small enumeration rather than bits in a `state`
/// word because they are exclusive — a contact is in exactly one of them —
/// and a bitmask would let a shim describe a finger that both began and
/// ended.
pub const TOUCH_BEGAN: u32 = 0;
/// A contact moved: a touch `pointermove`.
pub const TOUCH_MOVED: u32 = 1;
/// A contact was lifted: a touch `pointerup`.
pub const TOUCH_ENDED: u32 = 2;
/// A contact was taken away: a touch `pointercancel`.
pub const TOUCH_CANCELLED: u32 = 3;

/// The phase word of [`__crcbl_web_touch`], or `None` for one this ABI does
/// not name.
const fn touch_phase(phase: u32) -> Option<TouchPhase> {
    match phase {
        TOUCH_BEGAN => Some(TouchPhase::Began),
        TOUCH_MOVED => Some(TouchPhase::Moved),
        TOUCH_ENDED => Some(TouchPhase::Ended),
        TOUCH_CANCELLED => Some(TouchPhase::Cancelled),
        _ => None,
    }
}

/// The modifier half of a `state` word.
fn modifiers(state: u32) -> Modifiers {
    let mut modifiers = Modifiers::empty();
    modifiers.set(Modifiers::CTRL, state & STATE_CTRL != 0);
    modifiers.set(Modifiers::SHIFT, state & STATE_SHIFT != 0);
    modifiers.set(Modifiers::ALT, state & STATE_ALT != 0);
    modifiers.set(Modifiers::SUPER, state & STATE_SUPER != 0);
    modifiers
}

/// Borrows a UTF-8 string the shim wrote into wasm memory.
///
/// # Safety
///
/// `ptr` must be null, or point to `len` initialised bytes that stay valid
/// and unwritten for the duration of the call. That is the shim's half of
/// the ABI: it copies the string into the wasm heap immediately before the
/// call and does not touch it again until the call returns.
unsafe fn borrow_str<'a>(ptr: *const u8, len: u32) -> Option<&'a str> {
    if ptr.is_null() || len == 0 {
        return None;
    }
    // SAFETY: the caller's obligation above is exactly `from_raw_parts`'s.
    let bytes = unsafe { core::slice::from_raw_parts(ptr, len as usize) };
    core::str::from_utf8(bytes).ok()
}

/// Announces which canvas this wasm instance drives. Call before `open`.
#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
pub unsafe extern "C" fn __crcbl_web_canvas(canvas: u32) {
    CANVAS.with(|slot| slot.set(canvas));
}

/// The address the shim writes a key event's two strings to.
///
/// Stable for the life of the thread, so a shim may read it once. It is
/// **wasm's** buffer: JS writes into it and calls
/// [`__crcbl_web_key`] immediately, and nothing else may be interleaved
/// between the write and the call.
///
/// This exists because `__crcbl_web_key` takes pointers *in*, and a browser
/// has no way to obtain an address inside wasm memory except from an export
/// that hands one out — the same reason
/// [`crcbl-store`](https://docs.rs/crcbl-store)'s fetch and OPFS entry
/// points each publish a scratch buffer. Without it the key ABI was
/// specified but not callable: the module docs said the shim "copies the
/// string into the wasm heap immediately before the call" and gave it
/// nowhere to copy to. Found while writing that shim (P5.8).
#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
pub extern "C" fn __crcbl_web_key_scratch_ptr() -> *mut u8 {
    KEY_SCRATCH.with(|slot| slot.as_ptr().cast::<u8>())
}

/// How many bytes may be written there: [`KEY_SCRATCH_CAPACITY`].
///
/// Read it rather than assuming the constant — the two are the same number
/// today and a shim that hard-codes it is a shim that keeps working after
/// the number changes and then starts corrupting the frame after the buffer.
#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
pub extern "C" fn __crcbl_web_key_scratch_capacity() -> u32 {
    u32::try_from(KEY_SCRATCH_CAPACITY).unwrap_or(u32::MAX)
}

/// Called once per `requestAnimationFrame` with `performance.now()`.
///
/// Nothing is stamped with this — every input event carries its own
/// `timeStamp`. It is the reference point
/// [`align_event_clock`](crate::Shell::align_event_clock) subtracts.
#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
pub unsafe extern "C" fn __crcbl_web_frame(now_ms: f64) {
    with_bridge(|bridge| bridge.frame_ms = now_ms);
}

/// The canvas's size changed — initial layout, or `ResizeObserver`.
///
/// `scale` is `devicePixelRatio`, which is legitimately below 1 on a
/// zoomed-out page, so it is passed through rather than clamped up to 1.
/// Only a non-positive value — which no browser reports — falls back.
#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
pub unsafe extern "C" fn __crcbl_web_resize(canvas: u32, width: u32, height: u32, scale: f64) {
    let scale_factor = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    queue_for(canvas, |window, _| ShellEvent::Resized {
        window,
        size: PhysicalSize::new(width, height),
        scale_factor,
    });
}

/// The canvas gained or lost keyboard focus.
#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
pub unsafe extern "C" fn __crcbl_web_focus(canvas: u32, state: u32) {
    queue_for(canvas, |window, _| ShellEvent::Focus {
        window,
        focused: state & STATE_EDGE != 0,
    });
}

/// The canvas entered or left the document's fullscreen element.
///
/// **The page owns the gesture, the engine owns the state.** A browser
/// grants `requestFullscreen` only from inside a user-gesture handler, and
/// wasm is never inside one: the shim's `keydown` listener is, a
/// `requestAnimationFrame` callback is not, and the engine only sees a key
/// on the frame *after* it was pressed. So the shim calls
/// `requestFullscreen` itself and reports the outcome here, exactly as a
/// compositor answers [`Shell::set_mode`](crate::Shell::set_mode) with a
/// configure rather than obeying it. The answer may also be one nobody
/// asked for — Escape leaves fullscreen without any key reaching the engine
/// — which is the case
/// [`WindowState::mode_request_honoured`](crate::WindowState::mode_request_honoured)
/// exists for.
///
/// `state & STATE_EDGE` means the canvas *is* the fullscreen element.
#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
pub unsafe extern "C" fn __crcbl_web_fullscreen(canvas: u32, state: u32) {
    let entered = state & STATE_EDGE != 0;
    with_bridge(|bridge| {
        if bridge.canvas == canvas {
            bridge.fullscreen = entered;
        }
    });
}

/// The page is going away — `beforeunload`, or a close button the page
/// draws itself.
///
/// A *question*: the window stays open until
/// [`reply_close_request`](crate::Shell::reply_close_request) answers it.
#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
pub unsafe extern "C" fn __crcbl_web_close(canvas: u32) {
    queue_for(canvas, |window, _| ShellEvent::CloseRequested { window });
}

/// A `keydown` or `keyup`.
///
/// `code` is `KeyboardEvent.code` (the physical key) and `key` is
/// `KeyboardEvent.key` (what it produced); both are UTF-8 in wasm memory.
/// `time_ms` is the event's own `timeStamp`.
///
/// # And the text it commits
///
/// A press that produced a printable character queues a
/// [`ShellEvent::TextCommit`] straight after the
/// [`Key`](ShellEvent::Key) — the order the X11 and Wayland backends push
/// the pair in, and the order a text field needs: the key edge is what a
/// binding reads, and the character is what an editable widget inserts.
/// [`text_of`] decides what counts as a character; the two conditions it
/// cannot see are decided here.
///
/// * **A release commits nothing**, on every backend. Only `STATE_EDGE`
///   does.
/// * **`Ctrl` or `Meta` held makes the press a shortcut**, not typing —
///   debug-console decision 5 in `docs/tooling.md`. `Ctrl+A` would
///   otherwise type an `a` into whatever has the caret, because a browser
///   reports `key: "a"` for it all the same.
///
/// A **repeat** does commit, and that is deliberate: holding a key down in
/// a text field types it over and over on every platform, and the engine's
/// debug console swallows the repeats of its own toggle key for exactly
/// that reason.
///
/// `Alt` alone is left alone, so `Alt`-composed characters — the third
/// level of a European layout — still type. **So does `AltGr`**, which
/// Windows and X11 both report as `Ctrl`+`Alt`: the shim reads the
/// browser's own `getModifierState("AltGraph")` into [`STATE_ALT_GRAPH`],
/// and a `Ctrl` that comes with it is `AltGr`'s and not a shortcut's, so
/// `@` on a German layout types. Treating every `Ctrl`+`Alt` as text was
/// declined: it would type a character for each `Ctrl+Alt+<key>` shortcut
/// on a layout with no `AltGr`.
///
/// # Safety
///
/// `code_ptr`/`key_ptr` must satisfy the contract on `borrow_str`.
#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
pub unsafe extern "C" fn __crcbl_web_key(
    canvas: u32,
    code_ptr: *const u8,
    code_len: u32,
    key_ptr: *const u8,
    key_len: u32,
    time_ms: f64,
    state: u32,
) {
    // SAFETY: forwarded from this function's own safety contract.
    let code = unsafe { borrow_str(code_ptr, code_len) }.unwrap_or_default();
    // SAFETY: likewise.
    let key = unsafe { borrow_str(key_ptr, key_len) }.unwrap_or_default();
    queue_for(canvas, |window, bridge| ShellEvent::Key {
        window,
        device: DeviceId::UNKNOWN,
        time: event_time(bridge, time_ms),
        scancode: scancode_of(code),
        key_code: key_code_of(code),
        keysym: keysym_of(key),
        // `key` already has Caps Lock applied and nothing says what it
        // would be without; see the field's docs.
        shortcut_keysym: keysym_of(key),
        state: edge(state),
        repeat: state & STATE_REPEAT != 0,
        modifiers: modifiers(state),
    });
    let shortcut =
        state & STATE_SUPER != 0 || (state & STATE_CTRL != 0 && state & STATE_ALT_GRAPH == 0);
    let typing = state & STATE_EDGE != 0 && !shortcut;
    if let Some(text) = typing.then(|| text_of(key)).flatten() {
        queue_for(canvas, |window, bridge| ShellEvent::TextCommit {
            window,
            time: event_time(bridge, time_ms),
            text,
        });
    }
}

/// A `pointermove`.
///
/// `x`/`y` are the position in device pixels and `dx`/`dy` are
/// `movementX`/`movementY` scaled the same way. **Which of the two pairs
/// survives is not the shim's call**: it passes both and the bridge's
/// `pointer_locked` decides, because [`__crcbl_web_pointer_button`] and
/// [`__crcbl_web_pointer_wheel`] have to suppress their positions under the
/// same lock and only the bridge sees all three. A locked event carries the
/// delta and no `abs`; an unlocked one carries the position and no delta,
/// since `movementX` off the lock is a difference of adjusted positions and
/// [`RAW_POINTER_MOTION`](crate::ShellCaps::RAW_POINTER_MOTION) means more
/// than "a number arrived".
///
/// No `state` word: [`ShellEvent::PointerMotion`] carries no modifiers, and
/// a parameter that exists only to be discarded invites someone to use it
/// for something it is not.
#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
pub unsafe extern "C" fn __crcbl_web_pointer_motion(
    canvas: u32,
    time_ms: f64,
    x: f64,
    y: f64,
    dx: f64,
    dy: f64,
) {
    queue_for(canvas, |window, bridge| {
        let locked = bridge.pointer_locked;
        ShellEvent::PointerMotion {
            window,
            device: DeviceId::UNKNOWN,
            time: event_time(bridge, time_ms),
            abs: (!locked).then(|| PhysicalPoint::new(x, y)),
            raw_delta: locked.then_some((dx, dy)),
        }
    });
}

/// Whether the engine wants the pointer locked, for the shim to poll.
///
/// The *request* — what [`set_pointer_mode`](crate::Shell::set_pointer_mode)
/// was last given — and not whether the browser granted it. The shim polls
/// this once per frame and arms the gesture that can complete it; see the
/// module docs for why the request is published rather than pushed.
///
/// `0` for a canvas this shell does not own, and `0` when there is no shell
/// on this thread at all: the same "an event with nowhere to go" case every
/// other entry point has, answered with the only value that cannot make a
/// page act.
#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
pub extern "C" fn __crcbl_web_pointer_lock_wanted(canvas: u32) -> u32 {
    let mut wanted = 0;
    with_bridge(|bridge| {
        if bridge.canvas == canvas && bridge.pointer_lock_wanted {
            wanted = 1;
        }
    });
    wanted
}

/// Where the canvas's CSS `cursor` value starts in wasm memory.
///
/// The shim reads `len` bytes from here once a frame and writes them to
/// `canvas.style.cursor`; see
/// [`Bridge::cursor_css`](super::Bridge::cursor_css). The value is a
/// `&'static str` in the module's own rodata, so the address is stable and
/// there is nothing for the shim to free.
///
/// `0` for a canvas this shell does not own and `0` when there is no shell
/// on this thread, which pairs with the length below being `0` — together
/// they say "no request", and the shim clears the inline style rather than
/// reading a byte.
///
/// **A wasm32 address**, which is the only target that calls this. The
/// module also compiles under `cfg(test)` on a 64-bit host, where the cast
/// truncates and the answer is not a usable address; the tests there check
/// which string is published, never dereference it.
#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
pub extern "C" fn __crcbl_web_cursor_ptr(canvas: u32) -> u32 {
    let mut ptr = 0;
    with_bridge(|bridge| {
        // `is_empty` and not just the canvas check: an empty `&str` still
        // has a non-null pointer — Rust gives it a dangling aligned one —
        // so publishing it unconditionally would answer "no request" with
        // an address, and the two halves would disagree.
        if bridge.canvas == canvas && !bridge.cursor_css.is_empty() {
            ptr = bridge.cursor_css.as_ptr() as usize as u32;
        }
    });
    ptr
}

/// How many bytes the canvas's CSS `cursor` value is.
///
/// Read together with [`__crcbl_web_cursor_ptr`], and `0` in every case
/// that answers `0` — including the one where there is simply no request:
/// before a window is created and after it is destroyed the bridge
/// publishes an empty string, which is how this shell says "the page's own
/// cursor" rather than naming a keyword nobody asked for.
///
/// Two calls rather than one packed return because a wasm32 pointer is a
/// whole `u32` with no bits to spare. Nothing can move between them: the
/// shim is the only caller, it calls them back to back, and the value is
/// static.
#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
pub extern "C" fn __crcbl_web_cursor_len(canvas: u32) -> u32 {
    let mut len = 0;
    with_bridge(|bridge| {
        if bridge.canvas == canvas {
            len = bridge.cursor_css.len() as u32;
        }
    });
    len
}

/// The canvas became, or stopped being, the document's `pointerLockElement`.
///
/// `state & STATE_EDGE` means the pointer *is* locked to this canvas. As
/// with [`__crcbl_web_fullscreen`], the answer may be one nobody asked for
/// — Escape releases the lock, and a `pointerlockerror` ends a request that
/// no key or click will ever report — so this is the engine's only source
/// of truth about it. What a consumer reads of the lock while it holds is
/// the shape of the [`PointerMotion`](ShellEvent::PointerMotion) that
/// follows: there is no `ShellEvent` for "the pointer mode changed".
///
/// # A lock the browser takes back is a focus loss
///
/// One exit does queue an event: the one **the engine did not ask for**.
/// The lock was held, the shell still wants it, and the pointer came back
/// anyway — the player pressed Escape, which this shell will never see as a
/// key because the browser spends it on the lock itself, or the tab went
/// away under them. It arrives as [`Focus`](ShellEvent::Focus) with
/// `focused` clear, the event a loop already discharges by releasing every
/// held key and pausing, rather than as a second rule that would have to be
/// written into every game: the player stepped out either way, and
/// `crcbl::engine::lose_focus` is what that means here. The canvas keeps
/// `document.activeElement` across such an exit, so
/// [`window_state`](crate::Shell::window_state) reports the canvas
/// unfocused while the DOM still has it — until the page's next real
/// `focus` or `blur` says otherwise, which is the only thing that moves it
/// back.
///
/// The two exits that queue nothing are the ones nobody stepped out of: a
/// release this shell asked for through
/// [`set_pointer_mode`](crate::Shell::set_pointer_mode), which clears the
/// request before the shim's poll calls `exitPointerLock`; and a
/// `pointerlockerror` on a request that was never granted, which would
/// otherwise pause a game for a lock it never had.
#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
pub unsafe extern "C" fn __crcbl_web_pointer_lock(canvas: u32, state: u32) {
    let locked = state & STATE_EDGE != 0;
    // Decided under the bridge borrow and queued outside it: `queue_for`
    // takes that same borrow, and nesting them would panic.
    let mut taken_back = false;
    with_bridge(|bridge| {
        if bridge.canvas == canvas {
            taken_back = bridge.pointer_locked && !locked && bridge.pointer_lock_wanted;
            bridge.pointer_locked = locked;
        }
    });
    if taken_back {
        queue_for(canvas, |window, _| ShellEvent::Focus {
            window,
            focused: false,
        });
    }
}

/// A `pointerdown` or `pointerup`. `button` is `MouseEvent.button`.
///
/// The position is dropped while the pointer is locked, for the reason
/// [`__crcbl_web_pointer_motion`] drops its `abs`: `clientX`/`clientY` are
/// frozen at wherever the lock was taken, so a click reported there is a
/// click somewhere the player is not looking.
#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
pub unsafe extern "C" fn __crcbl_web_pointer_button(
    canvas: u32,
    time_ms: f64,
    x: f64,
    y: f64,
    button: u32,
    state: u32,
) {
    let button = pointer_button(button);
    queue_for(canvas, |window, bridge| ShellEvent::Button {
        window,
        device: DeviceId::UNKNOWN,
        time: event_time(bridge, time_ms),
        button,
        state: edge(state),
        position: (!bridge.pointer_locked).then(|| PhysicalPoint::new(x, y)),
        modifiers: modifiers(state),
    });
}

/// A `wheel`, in pixels. No position while the pointer is locked, for the
/// reason [`__crcbl_web_pointer_button`] has none.
#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
pub unsafe extern "C" fn __crcbl_web_pointer_wheel(
    canvas: u32,
    time_ms: f64,
    x: f64,
    y: f64,
    delta_x: f64,
    delta_y: f64,
    state: u32,
) {
    queue_for(canvas, |window, bridge| ShellEvent::Wheel {
        window,
        device: DeviceId::UNKNOWN,
        time: event_time(bridge, time_ms),
        delta: ScrollDelta::Pixels {
            x: delta_x,
            y: delta_y,
        },
        position: (!bridge.pointer_locked).then(|| PhysicalPoint::new(x, y)),
        modifiers: modifiers(state),
    });
}

/// One contact of a touch gesture: `pointerdown`, `pointermove`,
/// `pointerup` or `pointercancel` whose `pointerType` is `"touch"`.
///
/// **Every contact, primary or not**, which is the difference this entry
/// point exists to make: the shim's pointer calls above carry the primary
/// contact only — a browser's own mouse emulation, and what a game bound to
/// [`PointerButton`] plays with — and a second finger had nowhere to go
/// before this. The two streams overlap on the primary contact by design;
/// [`ShellEvent::Touch`] carries the argument.
///
/// `contact` is the DOM `pointerId`. The browser guarantees exactly what
/// [`ContactId`] promises — distinct for contacts that are down together,
/// constant for the life of a gesture, reusable afterwards — so it is
/// passed through rather than renumbered into ids of our own, which would
/// be a second identity to keep in step with the browser's.
///
/// `phase` is one of [`TOUCH_BEGAN`], [`TOUCH_MOVED`], [`TOUCH_ENDED`] or
/// [`TOUCH_CANCELLED`]. Anything else is dropped with a log line rather
/// than guessed at: an unknown phase mapped onto `Moved` would report a
/// finger that is still down after it has gone.
///
/// **The pointer lock does not reach this entry point**, unlike
/// [`__crcbl_web_pointer_motion`] and the two beside it. A contact's
/// coordinate is the whole content of a touch event — there is no delta to
/// fall back on — and Pointer Lock is a statement about a *cursor*, which a
/// finger does not have. The shim keeps the two apart at the source by
/// letting only a mouse gesture take the lock, so a locked canvas is one
/// nobody is touching.
#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
pub unsafe extern "C" fn __crcbl_web_touch(
    canvas: u32,
    time_ms: f64,
    x: f64,
    y: f64,
    contact: u32,
    phase: u32,
) {
    let Some(phase) = touch_phase(phase) else {
        crcbl_core::log::debug!("web shim touch with unknown phase {phase} dropped");
        return;
    };
    queue_for(canvas, |window, bridge| ShellEvent::Touch {
        window,
        device: DeviceId::UNKNOWN,
        time: event_time(bridge, time_ms),
        contact: ContactId(contact),
        phase,
        position: PhysicalPoint::new(x, y),
    });
}

/// A `pointerenter` or `pointerleave`.
#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
pub unsafe extern "C" fn __crcbl_web_pointer_focus(
    canvas: u32,
    time_ms: f64,
    x: f64,
    y: f64,
    state: u32,
) {
    let entered = state & STATE_EDGE != 0;
    queue_for(canvas, |window, bridge| ShellEvent::PointerFocus {
        window,
        device: DeviceId::UNKNOWN,
        time: event_time(bridge, time_ms),
        entered,
        position: entered.then(|| PhysicalPoint::new(x, y)),
    });
}

/// Pressed on the positive edge, released otherwise.
fn edge(state: u32) -> ButtonState {
    if state & STATE_EDGE != 0 {
        ButtonState::Pressed
    } else {
        ButtonState::Released
    }
}

/// `MouseEvent.button` in the engine's vocabulary.
///
/// The DOM numbering is fixed for the first five; anything past it keeps the
/// browser's index, saturated rather than truncated into the `u16` — a
/// wrapped index would name a *different*, plausible button.
fn pointer_button(button: u32) -> PointerButton {
    match button {
        0 => PointerButton::Left,
        1 => PointerButton::Middle,
        2 => PointerButton::Right,
        3 => PointerButton::Back,
        4 => PointerButton::Forward,
        other => PointerButton::Other(u16::try_from(other).unwrap_or(u16::MAX)),
    }
}
