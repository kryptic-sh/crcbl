//! Where Win32 input meets the system: raw-input registration, the clip, the
//! cursor, and the translation of what the window procedure recorded into
//! [`ShellEvent`]s.
//!
//! The arithmetic is in [`keys`] and [`mod@pointer`] and is tested on any host;
//! this module is what cannot be — every function here either calls into
//! `user32` or needs the shell's `&mut self`.
//!
//! # Decision: raw input is registered once and never removed
//!
//! `RegisterRawInputDevices` is a **process** registration, keyed by HID usage,
//! exactly as a window class is a process registration keyed by name — so it
//! gets the same treatment for the same reasons, behind a [`OnceLock`] and never
//! unregistered. Removing it on drop would break a second [`Win32Shell`] still
//! running in the same process, and there is nothing to reclaim: an unused
//! registration costs a message that arrives only while one of our windows has
//! the keyboard focus.
//!
//! `hwndTarget` is null, which is the documented way to say "follow the keyboard
//! focus". That is not a shortcut, it is the behaviour this backend wants, and
//! it is the same conclusion the X11 backend reached from the opposite
//! direction. There, `XI_RawMotion` must be selected on the **root** and
//! therefore arrives while some other application is focused, so that backend
//! has to reconstruct the attribution by hand — "a first-person camera that
//! keeps turning while the player is typing in another window" is what it is
//! avoiding. Win32 gives that for free unless `RIDEV_INPUTSINK` is asked for,
//! and it is not.
//!
//! # Decision: locked is clip-plus-recentre, and the recentre is not optional
//!
//! [`ShellCaps::POINTER_LOCK`](crate::ShellCaps::POINTER_LOCK) names this
//! platform's technique in as many words — "Win32 clip-and-recentre" — and both
//! halves earn their place:
//!
//! * The **clip** is `ClipCursor` over the window's client rectangle in screen
//!   coordinates. It is what stops the pointer reaching another window, and it
//!   is the same call [`Confined`](crate::PointerMode::Confined) makes; the
//!   difference between the two modes is what is reported and whether the cursor
//!   is drawn, not how the pointer is bounded.
//! * The **recentre** is a `SetCursorPos` back to the middle when the pointer
//!   drifts more than a quarter of the window from it — the same rule and the
//!   same fraction as the X11 backend's, deliberately. A clipped pointer still
//!   *moves*, so it eventually rests against an edge; without the recentre,
//!   leaving the mode leaves the invisible cursor wherever it drifted to, which
//!   the user then finds in a corner.
//!
//! What the recentre is **not** needed for is the delta: raw input is read
//! before the cursor is moved at all, so a locked camera's aim is unaffected by
//! either the clip or the warp. That is the whole reason
//! [`PointerMotion::abs`](crate::ShellEvent::PointerMotion) is suppressed while
//! locked rather than being made to work — there is no honest absolute position,
//! and a synthetic one would look correct until the day it did not.
//!
//! # Decision: the cursor is hidden for the focused window, not for any window
//!
//! `ShowCursor`'s count is per **thread**, and every window of a shell is on
//! one thread — so "hide the cursor" cannot be scoped to a window by the API
//! itself. The rule this backend applies is that the cursor is hidden while the
//! window that has the keyboard focus wants it hidden, either by
//! [`PointerMode::Locked`] or by an explicit
//! [`set_cursor(None)`](crate::Shell::set_cursor).
//!
//! Keying on focus rather than on which window the pointer is inside has one
//! visible consequence and one useful one. The consequence: a focused window
//! that hid the cursor also hides it over another window of the *same* shell.
//! The useful part: losing focus un-hides, so alt-tabbing away from a game in
//! mouselook does not leave the desktop without a pointer. The count cannot
//! escape onto another application's windows in any case — it applies only while
//! the cursor is over this thread's.

mod cursor;
mod ime;

#[cfg(test)]
pub(super) use cursor::client_screen_rect;
pub(super) use cursor::{
    apply_clip,
    reclip,
    release_clip,
    track_leave,
};
pub(super) use ime::{
    composition,
    composition_result,
    enable_ime,
    place_ime,
};

use core::ptr;
use std::sync::OnceLock;

use crcbl_core::KeyCode;
use crcbl_core::input::{
    ContactId,
    DeviceId,
    Keysym,
    Modifiers,
    Scancode,
    TouchPhase,
};

use crate::{
    PhysicalPoint,
    PointerMode,
    ShellEvent,
    WindowId,
};

use super::devices::{
    self,
    POINTER_DEVICE,
    TOUCH_DEVICE,
};
use super::events::RawEvent;
use super::ffi::{
    self,
    Handle,
    Lparam,
    RawInput,
    RawInputDevice,
    RawKeyboard,
    RawMouse,
    value,
};
use super::keys;
use super::pointer::{
    self,
    RawMotion,
};
use super::shell::Win32Shell;

/// One raw input report, as far as this backend reads it.
pub(super) enum RawReport {
    /// A mouse report, and the device that sent it.
    Mouse { device: Handle, mouse: RawMouse },
    /// A keyboard report, and the device that sent it.
    Keyboard {
        device: Handle,
        keyboard: RawKeyboard,
    },
}

/// A touch contact that is down, and where it was last seen.
///
/// Tracked so a `WM_POINTERCAPTURECHANGED`, which carries no position, can be
/// reported where the finger was, and so a contact this shell never saw land —
/// one that began before the window existed — never reaches the consumer as a
/// `Moved` or an `Ended` with no `Began`, which
/// [`TouchPhase::Began`] promises cannot
/// happen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Contact {
    window: WindowId,
    pointer_id: u32,
    position: PhysicalPoint,
}

/// Whether the process has asked for `WM_INPUT`. See the [module docs](self).
static RAW_INPUT: OnceLock<bool> = OnceLock::new();

/// A layout's character for a key, in the case XKB names it in.
///
/// `MAPVK_VK_TO_CHAR`'s "unshifted" means "with no dead key applied", not "with
/// no Shift": for a letter key it answers the **uppercase** letter. XKB — and
/// therefore [`Keysym`] and both Linux backends — names the lowercase symbol, so
/// a rebind menu would read `W` on Windows and `w` everywhere else for the same
/// physical key.
///
/// A character whose lowercase form is more than one codepoint (there are a
/// handful in Unicode, none of them on a keyboard) keeps its original form
/// rather than being truncated into a different letter.
fn unshifted(character: char) -> char {
    let mut lowered = character.to_lowercase();
    match (lowered.next(), lowered.next()) {
        (Some(single), None) => single,
        _ => character,
    }
}

/// Registers one generic-desktop usage for raw input, answering whether the
/// system accepted it.
///
/// No `RIDEV_INPUTSINK`: reports should stop when another application has the
/// keyboard, which is what a null target gives. No `RIDEV_NOLEGACY` either: the
/// legacy messages stay the source of every key and button event, and the raw
/// report only says which device sent it — see [`devices`].
/// `RIDEV_DEVNOTIFY` asks for `WM_INPUT_DEVICE_CHANGE`, which is how a removed
/// device's handle is forgotten before Windows reuses it.
fn register(usage: u16, what: &str) -> bool {
    let device = RawInputDevice {
        us_usage_page: value::HID_USAGE_PAGE_GENERIC,
        us_usage: usage,
        dw_flags: value::RIDEV_DEV_NOTIFY,
        hwnd_target: ptr::null_mut(),
    };
    // SAFETY: `device` is a fully initialised `RAWINPUTDEVICE` that outlives the
    // call — the system copies the registration — and the size argument is the
    // array element's own size, which the call validates.
    let ok = unsafe {
        ffi::RegisterRawInputDevices(&raw const device, 1, size_of::<RawInputDevice>() as u32)
    };
    if ok == 0 {
        // SAFETY: reads this thread's last error code, set by the call above.
        let error = unsafe { ffi::GetLastError() };
        crcbl_core::log::warn!(
            "RegisterRawInputDevices for the {what} failed with Win32 error {error}"
        );
        return false;
    }
    crcbl_core::log::debug!("raw {what} input is registered for this process");
    true
}

/// Registers the mouse and the keyboard for raw input, once per process.
///
/// Returns whether the **mouse** registration succeeded, which is what
/// [`RAW_POINTER_MOTION`](crate::ShellCaps::RAW_POINTER_MOTION) is latched from:
/// a shell that could not register it must not claim to deliver it. The
/// keyboard registration only names devices, so a refusal costs keys their
/// device and nothing else: they fall back to
/// [`KEYBOARD_DEVICE`](devices::KEYBOARD_DEVICE).
pub(super) fn register_raw_input() -> bool {
    *RAW_INPUT.get_or_init(|| {
        let mouse = register(value::HID_USAGE_GENERIC_MOUSE, "mouse");
        if !mouse {
            crcbl_core::log::warn!(
                "relative pointer motion will not be reported and RAW_POINTER_MOTION is clear"
            );
        }
        register(value::HID_USAGE_GENERIC_KEYBOARD, "keyboard");
        mouse
    })
}

/// The report a `WM_INPUT` carried, if it is a mouse or keyboard one.
///
/// # Safety
///
/// `l_param` must be the `HRAWINPUT` of a `WM_INPUT` currently being processed,
/// which is the only thing `GetRawInputData` accepts.
pub(super) unsafe fn read_raw(l_param: Lparam) -> Option<RawReport> {
    let mut report = RawInput::default();
    let mut size = size_of::<RawInput>() as u32;
    // SAFETY: the caller guarantees the handle; `report` is a live, initialised
    // buffer of exactly `size` bytes, and `header_size` is the header's own size
    // as the call requires. A report larger than our buffer — impossible for the
    // mouse and keyboard usages, the only ones registered — returns `u32::MAX`
    // rather than overrunning.
    let written = unsafe {
        ffi::GetRawInputData(
            l_param as Handle,
            value::RID_INPUT,
            (&raw mut report).cast(),
            &raw mut size,
            size_of::<ffi::RawInputHeader>() as u32,
        )
    };
    if written == u32::MAX || written == 0 {
        return None;
    }
    let device = report.header.h_device;
    // The header's type decides which arm the system wrote, and both arms are
    // plain integers that `RawInput::default` initialised in full, so reading
    // the one the type names is sound.
    match report.header.dw_type {
        value::RIM_TYPE_MOUSE => Some(RawReport::Mouse {
            device,
            // SAFETY: the header says the mouse arm was written.
            mouse: unsafe { report.data.mouse },
        }),
        value::RIM_TYPE_KEYBOARD => Some(RawReport::Keyboard {
            device,
            // SAFETY: the header says the keyboard arm was written.
            keyboard: unsafe { report.data.keyboard },
        }),
        _ => None,
    }
}

/// A raw input device's interface path, which [`devices::DeviceTable`] keys
/// ids by. `None` if the system will not say.
fn device_name(device: Handle) -> Option<String> {
    let mut length = 0u32;
    // SAFETY: a null buffer with a zero length asks only for the length the
    // name needs, in characters, which the call writes to `length`.
    unsafe {
        ffi::GetRawInputDeviceInfoW(
            device,
            value::RIDI_DEVICE_NAME,
            ptr::null_mut(),
            &raw mut length,
        )
    };
    if length == 0 {
        return None;
    }
    let mut name = vec![0u16; length as usize];
    // SAFETY: `name` holds exactly `length` characters, which is what `length`
    // tells the call it may write.
    let written = unsafe {
        ffi::GetRawInputDeviceInfoW(
            device,
            value::RIDI_DEVICE_NAME,
            name.as_mut_ptr().cast(),
            &raw mut length,
        )
    };
    if written == u32::MAX || written == 0 {
        return None;
    }
    name.truncate(written as usize);
    let name = String::from_utf16_lossy(&name);
    Some(name.trim_end_matches('\0').to_owned())
}

/// The extent an absolute `RAWMOUSE` coordinate is normalized over.
///
/// Two different rectangles depending on the report's flags — see
/// [`pointer::RawMotion`]. A zero from `GetSystemMetrics` (no display attached)
/// becomes one, so the division that follows cannot be by zero.
fn absolute_screen(flags: u16) -> (i32, i32) {
    let (width_index, height_index) = if RawMotion::is_virtual_desktop(flags) {
        (value::SM_CX_VIRTUAL_SCREEN, value::SM_CY_VIRTUAL_SCREEN)
    } else {
        (value::SM_CX_SCREEN, value::SM_CY_SCREEN)
    };
    // SAFETY: `GetSystemMetrics` takes an index by value and reads no memory of
    // ours; an unknown index answers zero rather than failing.
    let (width, height) = unsafe {
        (
            ffi::GetSystemMetrics(width_index),
            ffi::GetSystemMetrics(height_index),
        )
    };
    (width.max(1), height.max(1))
}

/// The modifiers in effect for the message the window procedure is handling.
///
/// `GetKeyboardState` rather than `GetAsyncKeyState`: the former is the
/// snapshot that belongs to the message currently being processed, and the
/// latter reads the hardware *now*.
///
/// **Only true inside the window procedure.** The thread's key state moves on
/// with every message retrieved, so read when the pump translates a batch it
/// describes the batch's end: a chord whose modifier went up in the same batch
/// — Control down, V, Control up, injected in one go — reported its V with no
/// Control. So the procedure reads it with each key, button and wheel message
/// and the raw event carries it.
pub(super) fn modifiers_now() -> Modifiers {
    let mut state = [0u8; 256];
    // SAFETY: `state` is a live, initialised array of exactly the 256 bytes
    // `GetKeyboardState` documents that it writes.
    if unsafe { ffi::GetKeyboardState(state.as_mut_ptr()) } == 0 {
        return Modifiers::empty();
    }
    keys::modifiers(&state)
}

impl Win32Shell {
    /// The symbol a key produces in the current layout.
    ///
    /// Two sources, and the split is [`keys::named_keysym`]'s: a key whose
    /// symbol cannot move with the layout answers from the table, and everything
    /// else is asked of the layout through `MapVirtualKeyW`.
    ///
    /// `MAPVK_VK_TO_CHAR` and **not** `ToUnicode`, which is the trap here.
    /// `ToUnicode` consumes dead-key state: calling it to label a key would eat
    /// the pending accent, so the `WM_CHAR` that was about to deliver `é` would
    /// deliver `e`. The mapping call has no such side effect. It answers the
    /// *unshifted* character, which is what a rebind menu and a shortcut label
    /// both want — `Ctrl+/` should read as `/` however the layout reaches it.
    fn keysym_of(key_code: Option<KeyCode>, virtual_key: u16) -> Keysym {
        if let Some(named) = key_code.and_then(keys::named_keysym) {
            return named;
        }
        // SAFETY: `MapVirtualKeyW` takes two integers by value and reads no
        // memory of ours.
        let mapped =
            unsafe { ffi::MapVirtualKeyW(u32::from(virtual_key), value::MAPVK_VK_TO_CHAR) };
        if mapped == 0 {
            // No translation — a key that produces no character in this layout.
            return Keysym::NONE;
        }
        // The top bit marks a dead key, whose *own* symbol is the diacritic and
        // not the character it will compose into. Masking it off is what the
        // documentation asks for.
        let Some(character) = char::from_u32(mapped & 0x7FFF_FFFF) else {
            return Keysym::NONE;
        };
        Keysym::from_char(unshifted(character))
    }

    /// The scan code a virtual key sits on in the current layout, as
    /// `MAPVK_VK_TO_VSC_EX` answers it: `0` for none, and the quirks
    /// [`keys::recovered_scancode`] corrects left in.
    fn layout_scancode(virtual_key: u16) -> u32 {
        // SAFETY: `MapVirtualKeyW` takes two integers by value and reads no
        // memory of ours.
        unsafe { ffi::MapVirtualKeyW(u32::from(virtual_key), value::MAPVK_VK_TO_VSC_EX) }
    }

    /// Turns one recorded input message into the events it produced.
    ///
    /// Split from [`translate`](Win32Shell) so the window-lifecycle half of that
    /// function stays readable; the two halves have no shared state beyond the
    /// window lookup the caller has already done.
    pub(super) fn translate_input(&mut self, event: RawEvent, window: Option<WindowId>) {
        let Some(window) = window else { return };
        match event {
            event @ (RawEvent::Key { .. } | RawEvent::Char { .. }) => {
                self.translate_key(window, event);
            }

            event @ (RawEvent::PointerMotion { .. }
            | RawEvent::PointerFocus { .. }
            | RawEvent::Button { .. }
            | RawEvent::Wheel { .. }) => self.translate_pointer(window, event),

            RawEvent::Touch {
                pointer_id,
                phase,
                position,
                millis,
                ..
            } => self.translate_touch(window, pointer_id, phase, position, millis),

            event @ (RawEvent::RawKey { .. } | RawEvent::RawMotion { .. }) => {
                self.translate_raw(window, event);
            }

            // The window-lifecycle half, which `translate` has already handled.
            RawEvent::Resized { .. }
            | RawEvent::Minimized { .. }
            | RawEvent::DpiChanged { .. }
            | RawEvent::Focus { .. }
            | RawEvent::CloseRequested { .. }
            | RawEvent::Destroyed { .. }
            | RawEvent::FilesDropped { .. }
            | RawEvent::MonitorsChanged
            | RawEvent::Preedit { .. }
            | RawEvent::Commit { .. }
            | RawEvent::AppBar { .. }
            | RawEvent::DeviceRemoved { .. } => {}
            #[cfg(feature = "accesskit")]
            RawEvent::AccessibilityActivated { .. } => {}
        }
    }

    /// Translates one keyboard or character message into [`ShellEvent::Key`],
    /// [`ShellEvent::TextCommit`], or a popup escape dismissal.
    fn translate_key(&mut self, window: WindowId, event: RawEvent) {
        match event {
            RawEvent::Key {
                scancode,
                virtual_key,
                state,
                repeat,
                modifiers,
                millis,
                ..
            } => {
                let time = self.event_time(millis);
                let key_code =
                    keys::key_code_or_recovered(scancode, virtual_key, Self::layout_scancode);
                // Paired off before the input method's verdict, so the raw
                // report a consumed key produced is not left for the next one.
                let device = self.attribution.key(scancode, state, millis);
                if !self
                    .consumed
                    .report(virtual_key, scancode, state.is_pressed())
                {
                    return;
                }
                let keysym = Self::keysym_of(key_code, virtual_key);
                let event = ShellEvent::Key {
                    window,
                    device,
                    time,
                    scancode: Scancode(scancode),
                    key_code,
                    keysym,
                    // `keysym_of` never applies Caps Lock: it reads the
                    // layout's unshifted character.
                    shortcut_keysym: keysym,
                    state,
                    repeat,
                    modifiers,
                };
                let popup = self
                    .window(window)
                    .ok()
                    .and_then(|state| state.popup)
                    .map(|popup| popup.input);
                let dismissed = crate::role::escape_dismisses(popup, &event);
                self.queue_event(event);
                if dismissed {
                    self.close_requested(window);
                }
            }

            RawEvent::Char { unit, millis, .. } => {
                let time = self.event_time(millis);
                let Some(character) = self.text.push(unit) else {
                    // The high half of a surrogate pair, or a code unit that is
                    // not a character at all. Neither is text yet.
                    return;
                };
                if !keys::is_text(character) {
                    return;
                }
                self.queue_event(ShellEvent::TextCommit {
                    window,
                    time,
                    text: character.to_string(),
                });
            }

            RawEvent::PointerMotion { .. }
            | RawEvent::PointerFocus { .. }
            | RawEvent::Button { .. }
            | RawEvent::Wheel { .. }
            | RawEvent::Touch { .. }
            | RawEvent::RawMotion { .. }
            | RawEvent::RawKey { .. }
            | RawEvent::Resized { .. }
            | RawEvent::Minimized { .. }
            | RawEvent::DpiChanged { .. }
            | RawEvent::Focus { .. }
            | RawEvent::CloseRequested { .. }
            | RawEvent::Destroyed { .. }
            | RawEvent::FilesDropped { .. }
            | RawEvent::MonitorsChanged
            | RawEvent::Preedit { .. }
            | RawEvent::Commit { .. }
            | RawEvent::AppBar { .. }
            | RawEvent::DeviceRemoved { .. } => {}
            #[cfg(feature = "accesskit")]
            RawEvent::AccessibilityActivated { .. } => {}
        }
    }

    /// Translates one pointer motion, focus, button, or wheel message.
    fn translate_pointer(&mut self, window: WindowId, event: RawEvent) {
        match event {
            RawEvent::PointerMotion { x, y, millis, .. } => {
                let time = self.event_time(millis);
                if self.pointer_mode_of(window) == PointerMode::Locked {
                    // A locked pointer has no meaningful absolute position —
                    // `PointerMotion` documents `abs: None` as the invariant of
                    // the mode — and the delta comes from raw input instead.
                    // Core motion is still worth having: it is what tells us the
                    // pointer has drifted towards an edge.
                    self.recentre_if_near_edge(window, x, y);
                    return;
                }
                self.queue_event(ShellEvent::PointerMotion {
                    window,
                    device: self.attribution.pointer(),
                    time,
                    abs: Some(PhysicalPoint::new(f64::from(x), f64::from(y))),
                    // `WM_MOUSEMOVE` is accelerated and clipped, so it is never
                    // `raw_delta`; `WM_INPUT` delivers that separately.
                    raw_delta: None,
                });
            }

            RawEvent::PointerFocus {
                entered,
                x,
                y,
                millis,
                ..
            } => {
                let time = self.event_time(millis);
                self.queue_event(ShellEvent::PointerFocus {
                    window,
                    device: self.attribution.pointer(),
                    time,
                    entered,
                    position: entered.then(|| PhysicalPoint::new(f64::from(x), f64::from(y))),
                });
            }

            RawEvent::Button {
                button,
                state,
                x,
                y,
                modifiers,
                millis,
                ..
            } => {
                let time = self.event_time(millis);
                let device = self.attribution.button(button, state, millis);
                self.queue_event(ShellEvent::Button {
                    window,
                    device,
                    time,
                    button,
                    state,
                    position: self.position_or_none(window, x, y),
                    modifiers,
                });
            }

            RawEvent::Wheel {
                horizontal,
                ticks,
                x,
                y,
                modifiers,
                millis,
                ..
            } => {
                let time = self.event_time(millis);
                let device = self.attribution.wheel(horizontal, millis);
                self.queue_event(ShellEvent::Wheel {
                    window,
                    device,
                    time,
                    delta: pointer::wheel(horizontal, ticks),
                    position: self.position_or_none(window, x, y),
                    modifiers,
                });
            }

            RawEvent::Key { .. }
            | RawEvent::Char { .. }
            | RawEvent::Touch { .. }
            | RawEvent::RawMotion { .. }
            | RawEvent::RawKey { .. }
            | RawEvent::Resized { .. }
            | RawEvent::Minimized { .. }
            | RawEvent::DpiChanged { .. }
            | RawEvent::Focus { .. }
            | RawEvent::CloseRequested { .. }
            | RawEvent::Destroyed { .. }
            | RawEvent::FilesDropped { .. }
            | RawEvent::MonitorsChanged
            | RawEvent::Preedit { .. }
            | RawEvent::Commit { .. }
            | RawEvent::AppBar { .. }
            | RawEvent::DeviceRemoved { .. } => {}
            #[cfg(feature = "accesskit")]
            RawEvent::AccessibilityActivated { .. } => {}
        }
    }

    /// Translates one raw input report (`WM_INPUT`), attributing its device and
    /// queuing raw pointer motion.
    fn translate_raw(&mut self, window: WindowId, event: RawEvent) {
        match event {
            RawEvent::RawKey {
                device,
                make_code,
                flags,
                millis,
                ..
            } => {
                let device = self.device_id(device);
                if let Some(scancode) = devices::raw_scancode(make_code, flags) {
                    let pressed = flags & value::RI_KEY_BREAK == 0;
                    self.attribution.raw_key(scancode, pressed, device, millis);
                }
            }

            RawEvent::RawMotion {
                device,
                flags,
                buttons,
                x,
                y,
                millis,
                ..
            } => {
                let time = self.event_time(millis);
                // Recorded before anything can return: a report with button
                // edges and no motion still names the device of those clicks.
                let device = self.device_id(device);
                self.attribution.raw_mouse(buttons, device, millis);
                let screen = absolute_screen(flags);
                let Some(delta) = self.raw_motion.delta(flags, x, y, screen) else {
                    return;
                };
                let locked = self.pointer_mode_of(window) == PointerMode::Locked;
                self.queue_event(ShellEvent::PointerMotion {
                    window,
                    // The report's own device, exactly: no matching involved.
                    device: device.unwrap_or(POINTER_DEVICE),
                    time,
                    abs: if locked {
                        None
                    } else {
                        self.pointer_position(window)
                    },
                    raw_delta: Some(delta),
                });
            }

            RawEvent::Key { .. }
            | RawEvent::Char { .. }
            | RawEvent::PointerMotion { .. }
            | RawEvent::PointerFocus { .. }
            | RawEvent::Button { .. }
            | RawEvent::Wheel { .. }
            | RawEvent::Touch { .. }
            | RawEvent::Resized { .. }
            | RawEvent::Minimized { .. }
            | RawEvent::DpiChanged { .. }
            | RawEvent::Focus { .. }
            | RawEvent::CloseRequested { .. }
            | RawEvent::Destroyed { .. }
            | RawEvent::FilesDropped { .. }
            | RawEvent::MonitorsChanged
            | RawEvent::Preedit { .. }
            | RawEvent::Commit { .. }
            | RawEvent::AppBar { .. }
            | RawEvent::DeviceRemoved { .. } => {}
            #[cfg(feature = "accesskit")]
            RawEvent::AccessibilityActivated { .. } => {}
        }
    }

    /// The id of the device behind a raw report's `hDevice`, or `None` for
    /// injected input.
    fn device_id(&mut self, handle: isize) -> Option<DeviceId> {
        self.devices
            .resolve(handle, || device_name(handle as Handle))
    }

    /// One touch message as a [`ShellEvent::Touch`], keeping [`Contact`]s in
    /// step.
    ///
    /// A contact is reported from its `Began` to its `Ended` or `Cancelled` and
    /// at no other time. A second `Began` for an id still down means its end was
    /// lost — the window was not told, or the message went to a capture this
    /// window did not hold — so the stale contact is cancelled first rather than
    /// being handed to the consumer as a finger that landed twice.
    fn translate_touch(
        &mut self,
        window: WindowId,
        pointer_id: u32,
        phase: TouchPhase,
        position: Option<(i32, i32)>,
        millis: u32,
    ) {
        let time = self.event_time(millis);
        let tracked = self
            .contacts
            .iter()
            .position(|contact| contact.window == window && contact.pointer_id == pointer_id);
        let position = match (position, tracked) {
            (Some((x, y)), _) => PhysicalPoint::new(f64::from(x), f64::from(y)),
            (None, Some(index)) => self.contacts[index].position,
            // A capture change for a pointer that is not a contact here: a
            // mouse, or a finger that landed somewhere else.
            (None, None) => return,
        };
        let touch = |phase, position| ShellEvent::Touch {
            window,
            device: TOUCH_DEVICE,
            time,
            contact: ContactId(pointer_id),
            phase,
            position,
        };
        match (phase, tracked) {
            (TouchPhase::Began, Some(index)) => {
                let stale = self.contacts[index].position;
                self.queue_event(touch(TouchPhase::Cancelled, stale));
                self.contacts[index].position = position;
            }
            (TouchPhase::Began, None) => self.contacts.push(Contact {
                window,
                pointer_id,
                position,
            }),
            // Never seen landing, so there is nothing for the consumer to
            // continue or end.
            (_, None) => return,
            (TouchPhase::Moved, Some(index)) => self.contacts[index].position = position,
            (TouchPhase::Ended | TouchPhase::Cancelled, Some(index)) => {
                self.contacts.swap_remove(index);
            }
        }
        self.queue_event(touch(phase, position));
    }

    /// Drops the input state kept for `window`, which is being destroyed: its
    /// fingers and its composition can send nothing more, and a later window
    /// must not inherit them.
    pub(super) fn forget_input(&mut self, window: WindowId) {
        self.contacts.retain(|contact| contact.window != window);
        self.composing.forget(window);
    }
}
