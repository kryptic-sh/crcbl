//! `dlopen` loader, C types, constants, and function prototypes for
//! `libxkbcommon` and `libxkbcommon-x11`.

use core::ffi::{
    CStr,
    c_char,
    c_int,
    c_void,
};
use core::ptr;
use std::sync::OnceLock;

use super::compose::{
    ComposeLib,
    load_compose,
};

unsafe extern "C" {
    fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
    pub(super) fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
}
/// `RTLD_NOW`; see [`ffi`](crate::wayland::ffi).
const RTLD_NOW: c_int = 2;

/// `XKB_KEYMAP_FORMAT_TEXT_V1` — the only format there is.
pub(super) const KEYMAP_FORMAT_TEXT_V1: c_int = 1;
/// `XKB_STATE_MODS_DEPRESSED`.
pub(super) const STATE_MODS_DEPRESSED: c_int = 1 << 0;
/// `XKB_STATE_MODS_LATCHED`.
pub(super) const STATE_MODS_LATCHED: c_int = 1 << 1;
/// `XKB_STATE_MODS_LOCKED`.
pub(super) const STATE_MODS_LOCKED: c_int = 1 << 2;
/// `XKB_STATE_MODS_EFFECTIVE`.
pub(super) const STATE_MODS_EFFECTIVE: c_int = 1 << 3;
/// `XKB_STATE_LAYOUT_DEPRESSED`.
pub(super) const STATE_LAYOUT_DEPRESSED: c_int = 1 << 4;
/// `XKB_STATE_LAYOUT_LATCHED`.
pub(super) const STATE_LAYOUT_LATCHED: c_int = 1 << 5;
/// `XKB_STATE_LAYOUT_LOCKED`.
pub(super) const STATE_LAYOUT_LOCKED: c_int = 1 << 6;
/// `XKB_MOD_INVALID`.
pub(super) const MOD_INVALID: u32 = u32::MAX;

/// Opaque `struct xkb_context`.
#[repr(C)]
pub(super) struct XkbContext {
    _opaque: [u8; 0],
}
/// Opaque `struct xkb_keymap`.
#[repr(C)]
pub(super) struct XkbKeymap {
    _opaque: [u8; 0],
}
/// Opaque `struct xkb_state`.
#[repr(C)]
pub(super) struct XkbState {
    _opaque: [u8; 0],
}

/// The C prototypes this module asserts about libxkbcommon.
///
/// Same convention as [`ffi::prototype`](crate::wayland::ffi) — the type is named once
/// and used both in [`Lib`] and in the `transmute` that fills it. Every one is
/// copied from `xkbcommon/xkbcommon.h` and is ABI-stable across libxkbcommon
/// 1.x.
pub(super) mod prototype {
    use super::{
        XkbContext,
        XkbKeymap,
        XkbState,
        c_char,
        c_int,
    };

    /// `struct xkb_context *xkb_context_new(enum xkb_context_flags)`
    pub type ContextNew = unsafe extern "C" fn(c_int) -> *mut XkbContext;
    /// `void xkb_context_unref(struct xkb_context *)`
    pub type ContextUnref = unsafe extern "C" fn(*mut XkbContext);
    /// `struct xkb_keymap *xkb_keymap_new_from_buffer(struct xkb_context *,
    /// const char *buffer, size_t length, enum xkb_keymap_format,
    /// enum xkb_keymap_compile_flags)`
    pub type KeymapNewFromBuffer =
        unsafe extern "C" fn(*mut XkbContext, *const c_char, usize, c_int, c_int) -> *mut XkbKeymap;
    /// `void xkb_keymap_unref(struct xkb_keymap *)`
    pub type KeymapUnref = unsafe extern "C" fn(*mut XkbKeymap);
    /// `xkb_mod_index_t xkb_keymap_mod_get_index(struct xkb_keymap *, const char *)`
    pub type KeymapModGetIndex = unsafe extern "C" fn(*mut XkbKeymap, *const c_char) -> u32;
    /// `int xkb_keymap_key_repeats(struct xkb_keymap *, xkb_keycode_t)`
    pub type KeymapKeyRepeats = unsafe extern "C" fn(*mut XkbKeymap, u32) -> c_int;
    /// `struct xkb_state *xkb_state_new(struct xkb_keymap *)`
    pub type StateNew = unsafe extern "C" fn(*mut XkbKeymap) -> *mut XkbState;
    /// `void xkb_state_unref(struct xkb_state *)`
    pub type StateUnref = unsafe extern "C" fn(*mut XkbState);
    /// `enum xkb_state_component xkb_state_update_mask(struct xkb_state *,
    /// xkb_mod_mask_t depressed, latched, locked, xkb_layout_index_t
    /// depressed_layout, latched_layout, locked_layout)`
    pub type StateUpdateMask =
        unsafe extern "C" fn(*mut XkbState, u32, u32, u32, u32, u32, u32) -> c_int;
    /// `xkb_keysym_t xkb_state_key_get_one_sym(struct xkb_state *, xkb_keycode_t)`
    pub type StateKeyGetOneSym = unsafe extern "C" fn(*mut XkbState, u32) -> u32;
    /// `int xkb_state_key_get_utf8(struct xkb_state *, xkb_keycode_t, char *, size_t)`
    pub type StateKeyGetUtf8 =
        unsafe extern "C" fn(*mut XkbState, u32, *mut c_char, usize) -> c_int;
    /// `int xkb_state_mod_index_is_active(struct xkb_state *, xkb_mod_index_t,
    /// enum xkb_state_component)`
    pub type StateModIndexIsActive = unsafe extern "C" fn(*mut XkbState, u32, c_int) -> c_int;
    /// `enum xkb_state_component xkb_state_update_key(struct xkb_state *,
    /// xkb_keycode_t, enum xkb_key_direction)`
    pub type StateUpdateKey = unsafe extern "C" fn(*mut XkbState, u32, c_int) -> c_int;
    /// `xkb_mod_mask_t xkb_state_serialize_mods(struct xkb_state *,
    /// enum xkb_state_component)`
    pub type StateSerializeMods = unsafe extern "C" fn(*mut XkbState, c_int) -> u32;
    /// `xkb_layout_index_t xkb_state_serialize_layout(struct xkb_state *,
    /// enum xkb_state_component)`
    pub type StateSerializeLayout = unsafe extern "C" fn(*mut XkbState, c_int) -> u32;
}

/// The C prototypes this module asserts about **libxkbcommon-x11**.
///
/// A second library, loaded separately, because it is separately packaged: a
/// Wayland-only machine has libxkbcommon and no `-x11`, and the X11 backend has
/// to degrade rather than refuse to start. The objects it returns are ordinary
/// `xkb_keymap`/`xkb_state` values freed with the plain libxkbcommon
/// destructors, which is why [`Keymap`](super::Keymap) needs no second handle to drop them.
///
/// Copied from `xkbcommon/xkbcommon-x11.h`.
mod x11_prototype {
    use super::{
        XkbContext,
        XkbKeymap,
        XkbState,
        c_int,
        c_void,
    };

    /// `int xkb_x11_setup_xkb_extension(xcb_connection_t *, uint16_t major,
    /// uint16_t minor, enum xkb_x11_setup_xkb_extension_flags, uint16_t
    /// *major_out, uint16_t *minor_out, uint8_t *base_event_out, uint8_t
    /// *base_error_out)`
    pub type SetupXkbExtension = unsafe extern "C" fn(
        *mut c_void,
        u16,
        u16,
        c_int,
        *mut u16,
        *mut u16,
        *mut u8,
        *mut u8,
    ) -> c_int;
    /// `int32_t xkb_x11_get_core_keyboard_device_id(xcb_connection_t *)`
    pub type GetCoreKeyboardDeviceId = unsafe extern "C" fn(*mut c_void) -> i32;
    /// `struct xkb_keymap *xkb_x11_keymap_new_from_device(struct xkb_context *,
    /// xcb_connection_t *, int32_t device_id, enum xkb_keymap_compile_flags)`
    pub type KeymapNewFromDevice =
        unsafe extern "C" fn(*mut XkbContext, *mut c_void, i32, c_int) -> *mut XkbKeymap;
    /// `struct xkb_state *xkb_x11_state_new_from_device(struct xkb_keymap *,
    /// xcb_connection_t *, int32_t device_id)`
    pub type StateNewFromDevice =
        unsafe extern "C" fn(*mut XkbKeymap, *mut c_void, i32) -> *mut XkbState;
}

/// Every libxkbcommon entry point these backends use.
///
/// Every one of them is used; the same "audited by use" rule
/// [`ffi::Lib`](crate::wayland::ffi::Lib) states.
pub(super) struct Lib {
    pub(super) context_new: prototype::ContextNew,
    pub(super) context_unref: prototype::ContextUnref,
    pub(super) keymap_new_from_buffer: prototype::KeymapNewFromBuffer,
    pub(super) keymap_unref: prototype::KeymapUnref,
    pub(super) keymap_mod_get_index: prototype::KeymapModGetIndex,
    pub(super) keymap_key_repeats: prototype::KeymapKeyRepeats,
    pub(super) state_new: prototype::StateNew,
    pub(super) state_unref: prototype::StateUnref,
    pub(super) state_update_mask: prototype::StateUpdateMask,
    pub(super) state_update_key: prototype::StateUpdateKey,
    pub(super) state_key_get_one_sym: prototype::StateKeyGetOneSym,
    pub(super) state_key_get_utf8: prototype::StateKeyGetUtf8,
    pub(super) state_mod_index_is_active: prototype::StateModIndexIsActive,
    pub(super) state_serialize_mods: prototype::StateSerializeMods,
    pub(super) state_serialize_layout: prototype::StateSerializeLayout,
    /// The compose module, or `None` in a libxkbcommon without one.
    pub(super) compose: Option<ComposeLib>,
}

/// Every libxkbcommon-x11 entry point the X11 backend uses.
pub(super) struct X11Lib {
    pub(super) setup_xkb_extension: x11_prototype::SetupXkbExtension,
    pub(super) get_core_keyboard_device_id: x11_prototype::GetCoreKeyboardDeviceId,
    pub(super) keymap_new_from_device: x11_prototype::KeymapNewFromDevice,
    pub(super) state_new_from_device: x11_prototype::StateNewFromDevice,
}

/// The sonames tried, in order; see [`ffi::SONAMES`](crate::wayland::ffi).
const SONAMES: [&CStr; 2] = [c"libxkbcommon.so.0", c"libxkbcommon.so"];

/// As [`SONAMES`], for the X11 companion library.
const X11_SONAMES: [&CStr; 2] = [c"libxkbcommon-x11.so.0", c"libxkbcommon-x11.so"];

static LIB: OnceLock<Option<Lib>> = OnceLock::new();
static X11_LIB: OnceLock<Option<X11Lib>> = OnceLock::new();

pub(super) fn load() -> Option<&'static Lib> {
    LIB.get_or_init(load_uncached).as_ref()
}

pub(super) fn load_x11() -> Option<&'static X11Lib> {
    X11_LIB.get_or_init(load_x11_uncached).as_ref()
}

fn load_uncached() -> Option<Lib> {
    let mut handle = ptr::null_mut();
    for soname in SONAMES {
        // SAFETY: `soname` is a NUL-terminated literal and `RTLD_NOW` is a
        // valid flag. `dlopen` returns a handle or null and takes ownership of
        // nothing.
        handle = unsafe { dlopen(soname.as_ptr(), RTLD_NOW) };
        if !handle.is_null() {
            break;
        }
    }
    if handle.is_null() {
        crcbl_core::log::warn!(
            "libxkbcommon is not available: keys still map to KeyCode, but there \
             will be no keysyms and no text input"
        );
        return None;
    }

    /// Resolves one symbol or gives up on the whole library.
    macro_rules! symbol {
        ($name:literal, $ty:ty) => {{
            // SAFETY: `handle` is a live `dlopen` handle and the name is a
            // NUL-terminated literal.
            let raw = unsafe { dlsym(handle, concat!($name, "\0").as_ptr().cast()) };
            if raw.is_null() {
                crcbl_core::log::warn!("libxkbcommon has no symbol {}; degrading", $name);
                return None;
            }
            // SAFETY: `$ty` is the prototype `xkbcommon/xkbcommon.h` declares
            // for this symbol, and libxkbcommon's ABI is stable across 1.x.
            unsafe { core::mem::transmute::<*mut c_void, $ty>(raw) }
        }};
    }

    Some(Lib {
        context_new: symbol!("xkb_context_new", prototype::ContextNew),
        context_unref: symbol!("xkb_context_unref", prototype::ContextUnref),
        keymap_new_from_buffer: symbol!(
            "xkb_keymap_new_from_buffer",
            prototype::KeymapNewFromBuffer
        ),
        keymap_unref: symbol!("xkb_keymap_unref", prototype::KeymapUnref),
        keymap_mod_get_index: symbol!("xkb_keymap_mod_get_index", prototype::KeymapModGetIndex),
        keymap_key_repeats: symbol!("xkb_keymap_key_repeats", prototype::KeymapKeyRepeats),
        state_new: symbol!("xkb_state_new", prototype::StateNew),
        state_unref: symbol!("xkb_state_unref", prototype::StateUnref),
        state_update_mask: symbol!("xkb_state_update_mask", prototype::StateUpdateMask),
        state_update_key: symbol!("xkb_state_update_key", prototype::StateUpdateKey),
        state_key_get_one_sym: symbol!("xkb_state_key_get_one_sym", prototype::StateKeyGetOneSym),
        state_key_get_utf8: symbol!("xkb_state_key_get_utf8", prototype::StateKeyGetUtf8),
        state_mod_index_is_active: symbol!(
            "xkb_state_mod_index_is_active",
            prototype::StateModIndexIsActive
        ),
        state_serialize_mods: symbol!("xkb_state_serialize_mods", prototype::StateSerializeMods),
        state_serialize_layout: symbol!(
            "xkb_state_serialize_layout",
            prototype::StateSerializeLayout
        ),
        compose: load_compose(handle),
    })
}

fn load_x11_uncached() -> Option<X11Lib> {
    let mut handle = ptr::null_mut();
    for soname in X11_SONAMES {
        // SAFETY: `soname` is a NUL-terminated literal and `RTLD_NOW` is a
        // valid flag. `dlopen` returns a handle or null and takes ownership of
        // nothing.
        handle = unsafe { dlopen(soname.as_ptr(), RTLD_NOW) };
        if !handle.is_null() {
            break;
        }
    }
    if handle.is_null() {
        crcbl_core::log::warn!(
            "libxkbcommon-x11 is not available: keys still map to KeyCode, but there \
             will be no keysyms and no text input on X11"
        );
        return None;
    }

    /// Resolves one symbol or gives up on the whole library.
    macro_rules! symbol {
        ($name:literal, $ty:ty) => {{
            // SAFETY: `handle` is a live `dlopen` handle and the name is a
            // NUL-terminated literal.
            let raw = unsafe { dlsym(handle, concat!($name, "\0").as_ptr().cast()) };
            if raw.is_null() {
                crcbl_core::log::warn!("libxkbcommon-x11 has no symbol {}; degrading", $name);
                return None;
            }
            // SAFETY: `$ty` is the prototype `xkbcommon/xkbcommon-x11.h`
            // declares for this symbol, and the ABI is stable across 1.x.
            unsafe { core::mem::transmute::<*mut c_void, $ty>(raw) }
        }};
    }

    Some(X11Lib {
        setup_xkb_extension: symbol!(
            "xkb_x11_setup_xkb_extension",
            x11_prototype::SetupXkbExtension
        ),
        get_core_keyboard_device_id: symbol!(
            "xkb_x11_get_core_keyboard_device_id",
            x11_prototype::GetCoreKeyboardDeviceId
        ),
        keymap_new_from_device: symbol!(
            "xkb_x11_keymap_new_from_device",
            x11_prototype::KeymapNewFromDevice
        ),
        state_new_from_device: symbol!(
            "xkb_x11_state_new_from_device",
            x11_prototype::StateNewFromDevice
        ),
    })
}
