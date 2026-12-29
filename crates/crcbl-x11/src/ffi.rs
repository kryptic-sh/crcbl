//! Hand-written FFI to libxcb and libxcb-randr, and the wire structures an X11
//! client reads.
//!
//! # Decision: `dlopen`, not `#[link]`
//!
//! `crcbl-shell`'s backend registry has to be able to fail at *runtime*, and
//! `#[link(name = "xcb")]` makes a missing library kill the process in `ld.so`
//! before `crcbl_shell::open` ever runs — the argument `crcbl_wayland::ffi`
//! makes for libwayland, and it has more force here:
//!
//! * **X11 is the fallback, not the preference.** The Wayland entry failing is
//!   normal and expected on an X11 desktop; the X11 entry failing is normal and
//!   expected on a Wayland-only one. If either can pre-empt the loader, the
//!   list is decorative.
//! * **There are several libraries, not one.** libxcb is always present where
//!   there is an X server; `libxcb-randr` and the other extension libraries
//!   are separately packaged and a minimal container may have none of them.
//!   With `dlopen` a missing extension library is an error from [`load_randr`]
//!   that the caller degrades from — the shell clears a capability and logs a
//!   line — where with `DT_NEEDED` it would be a process that does not start.
//!
//! The same holds for a program outside the engine: a display configurator
//! linked against libxcb-randr would not start on a machine without it, where
//! this way it can say what is missing.
//!
//! ## Sharing the connection with the Vulkan WSI
//!
//! `crcbl-vk` hands the `xcb_connection_t*` and the `xcb_window_t` from
//! `crcbl_core::SurfaceTarget::Xcb` to `vkCreateXcbSurfaceKHR`, and the driver
//! calls libxcb on them. That works across the `dlopen` boundary for the
//! reason `crcbl_wayland::ffi` gives: the driver's own `DT_NEEDED` on
//! `libxcb.so.1` resolves to the object already mapped in this process. One
//! copy, one connection state, one sequence number space.
//!
//! # Decision: the typed request wrappers, not `xcb_send_request`
//!
//! libxcb exposes both. `xcb_send_request` takes an `xcb_protocol_request_t`
//! plus an iovec array and would let this module resolve four symbols instead
//! of fifty — at the cost of hand-encoding every request body, including the
//! padding rules, in Rust. The typed wrappers already encode exactly that, they
//! are the part of libxcb whose ABI is generated from the same protocol
//! description the server implements, and a mistake in one of them is a
//! compile error in C rather than a silently malformed request from us. The
//! symbol count is the price of not reimplementing the protocol encoder.
//!
//! # Which libraries, and why each one
//!
//! | Library | What it buys | Without it |
//! | --- | --- | --- |
//! | `libxcb.so.1` | the connection, windows, properties, selections, grabs | nothing — [`load`] fails |
//! | `libxcb-randr.so.0` | monitor geometry, refresh, primary | [`load_randr`] fails; the shell assumes one monitor covering the whole screen, refresh `0` |
//!
//! The extension libraries only a windowing backend needs — XInput 2, XKB,
//! libxcb-cursor, SHAPE and DRI3 — are loaded by `crcbl-shell`, with
//! [`open_library`] from here.

use core::ffi::{
    CStr,
    c_char,
    c_int,
    c_short,
    c_void,
};
use core::ptr;

mod randr;
mod xevent;
mod xproto;

pub use randr::{
    RandrCreateModeReply,
    RandrCrtcChange,
    RandrCrtcGammaSizeReply,
    RandrCrtcInfoReply,
    RandrGetCrtcTransformReply,
    RandrGetMonitorsReply,
    RandrGetOutputPropertyReply,
    RandrGetPanningReply,
    RandrLib,
    RandrListOutputPropertiesReply,
    RandrModeInfo,
    RandrMonitorInfo,
    RandrMonitorInfoIterator,
    RandrNotifyEvent,
    RandrOutputChange,
    RandrOutputInfoReply,
    RandrOutputPrimaryReply,
    RandrOutputProperty,
    RandrQueryOutputPropertyReply,
    RandrQueryVersionReply,
    RandrScreenChangeNotifyEvent,
    RandrScreenResourcesReply,
    RandrScreenSizeRangeReply,
    RandrSetCrtcConfigReply,
    RandrSetPanningReply,
    RenderTransform,
    load_randr,
    randr_notify,
};
pub use xevent::{
    ClientMessageEvent,
    ConfigureNotifyEvent,
    FocusEvent,
    InputEvent,
    MappingNotifyEvent,
    PropertyNotifyEvent,
    SelectionClearEvent,
    SelectionNotifyEvent,
    SelectionRequestEvent,
    SyntheticWindowNotify,
    WindowNotifyEvent,
    config_window,
    cw,
    event,
    event_mask,
    gc,
    value,
};
#[cfg(feature = "query-tree")]
pub use xproto::QueryTreeReply;
pub use xproto::{
    Connection,
    Cookie,
    Depth,
    DepthIterator,
    Extension,
    GenericError,
    GenericEvent,
    GetAtomNameReply,
    GetGeometryReply,
    GetInputFocusReply,
    GetPropertyReply,
    GetSelectionOwnerReply,
    GrabPointerReply,
    InternAtomReply,
    Lib,
    QueryExtensionReply,
    QueryPointerReply,
    Rectangle,
    Screen,
    ScreenIterator,
    Setup,
    TranslateCoordinatesReply,
    VisualType,
    VisualTypeIterator,
    load,
};

// ---------------------------------------------------------------------------
// The libraries
// ---------------------------------------------------------------------------

// The three loader functions and `free`, with a stable ABI, taken from libc,
// which `std` already links on every Unix target.
unsafe extern "C" {
    fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    fn dlerror() -> *const c_char;
    fn free(ptr: *mut c_void);
}

/// `RTLD_NOW`: resolve every symbol at `dlopen`, so a library missing one
/// fails there rather than at the first call.
const RTLD_NOW: c_int = 2;

/// `struct pollfd`: one descriptor for [`poll`].
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct PollFd {
    /// The descriptor.
    pub fd: c_int,
    /// What to wait for: [`POLLIN`].
    pub events: c_short,
    /// What happened, filled in by `poll`.
    pub revents: c_short,
}

/// `POLLIN`: there is data to read. The same on Linux and FreeBSD.
pub const POLLIN: c_short = 0x001;

/// `nfds_t`, [`poll`]'s descriptor count: `unsigned long` on Linux.
#[cfg(target_os = "linux")]
pub type Nfds = core::ffi::c_ulong;
/// `nfds_t` on FreeBSD: `unsigned int`.
#[cfg(target_os = "freebsd")]
pub type Nfds = core::ffi::c_uint;

// `poll(2)`, for waiting on the connection's descriptor: `Connection`'s reply
// deadline and `crcbl-shell`'s X11 event wait. From libc, like the loader.
unsafe extern "C" {
    /// `int poll(struct pollfd *fds, nfds_t nfds, int timeout)`
    pub fn poll(fds: *mut PollFd, nfds: Nfds, timeout: c_int) -> c_int;
}

/// The `xcb_extension_t*` an extension library's `id` holds — as
/// [`RandrLib::id`] — as libxcb wants it.
///
/// The descriptor is a mutable global inside the extension library that libxcb
/// initialises lazily under its own lock; this process never writes to it and
/// only ever hands it straight back to `xcb_get_extension_data`. It is stored
/// as an address so the surrounding struct needs no `unsafe impl Sync` — a raw
/// pointer in a `static` would otherwise require asserting thread-safety for a
/// whole struct in order to say it about one field.
#[inline]
#[must_use]
pub const fn extension_ptr(id: usize) -> *mut Extension {
    id as *mut Extension
}

/// Opens the first of `sonames` that will open, or returns null.
///
/// Public for the loaders of the extension libraries this crate does not
/// bind, which open theirs the same way.
///
/// # Safety
///
/// Opening a library runs its initialisers, which can do anything. Every
/// name must be a library whose initialisers are sound to run in this
/// process: a system library found by soname, never a path from input.
#[must_use]
pub unsafe fn open_library(sonames: &[&CStr]) -> *mut c_void {
    for soname in sonames {
        // SAFETY: `soname` is a `CStr`, so NUL-terminated, and `RTLD_NOW` is
        // a valid flag. `dlopen` either returns a handle or null; it does not
        // take ownership of the string. The caller vouches for the library.
        let handle = unsafe { dlopen(soname.as_ptr(), RTLD_NOW) };
        if !handle.is_null() {
            return handle;
        }
    }
    ptr::null_mut()
}

/// The loader's last error, copied out of its static buffer.
fn last_dl_error() -> String {
    // SAFETY: `dlerror` returns a pointer to a static buffer owned by the
    // loader, valid until the next call on this thread. It is copied out
    // immediately.
    unsafe {
        let message = dlerror();
        if message.is_null() {
            "not found".to_string()
        } else {
            CStr::from_ptr(message).to_string_lossy().into_owned()
        }
    }
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// Releases a reply or event libxcb allocated with `malloc`.
///
/// Every `xcb_*_reply` and `xcb_poll_for_event` hands over ownership of a
/// `malloc`'d block and expects `free`. A crate-level wrapper rather than a
/// bare `free` at forty call sites, so the pairing is one grep away.
///
/// # Safety
///
/// `ptr` must be null, or a block libxcb returned and that has not been freed.
#[inline]
pub unsafe fn free_reply<T>(ptr: *mut T) {
    if !ptr.is_null() {
        // SAFETY: the caller guarantees `ptr` came from libxcb's `malloc` and
        // is freed exactly once.
        unsafe { free(ptr.cast::<c_void>()) };
    }
}

#[cfg(test)]
mod tests {
    use core::ffi::c_uint;

    use super::*;

    #[test]
    fn the_wire_structures_match_the_c_layout() {
        // Getting these wrong reads past the end of a reply libxcb allocated,
        // or — worse — reads a field from the wrong offset and produces a
        // plausible number. The sizes are the ones `xcb/xproto.h` and
        // `xcb/randr.h` generate.
        assert_eq!(
            size_of::<GenericEvent>(),
            36,
            "32 wire bytes + full_sequence"
        );
        assert_eq!(size_of::<GenericError>(), 36);
        assert_eq!(size_of::<Setup>(), 40);
        assert_eq!(size_of::<Screen>(), 40);
        assert_eq!(size_of::<GetPropertyReply>(), 32);
        assert_eq!(size_of::<GetGeometryReply>(), 24);
        assert_eq!(size_of::<QueryPointerReply>(), 28);
        assert_eq!(size_of::<TranslateCoordinatesReply>(), 16);
        assert_eq!(size_of::<GetSelectionOwnerReply>(), 12);
        assert_eq!(size_of::<InternAtomReply>(), 12);
        assert_eq!(size_of::<GrabPointerReply>(), 8);
        assert_eq!(size_of::<QueryExtensionReply>(), 12);
        assert_eq!(size_of::<RandrModeInfo>(), 32);
        assert_eq!(size_of::<RandrCrtcInfoReply>(), 32);
        assert_eq!(size_of::<RandrOutputInfoReply>(), 36);
        assert_eq!(size_of::<GetAtomNameReply>(), 32);
        assert_eq!(size_of::<GetInputFocusReply>(), 12);
        assert_eq!(size_of::<RandrScreenSizeRangeReply>(), 32);
        assert_eq!(size_of::<RandrGetMonitorsReply>(), 32);
        assert_eq!(size_of::<RandrMonitorInfo>(), 24);
        assert_eq!(size_of::<RandrMonitorInfoIterator>(), 16);
        assert_eq!(size_of::<RandrCrtcGammaSizeReply>(), 32);
        assert_eq!(size_of::<RandrGetPanningReply>(), 36);
        assert_eq!(size_of::<RandrSetPanningReply>(), 12);
        assert_eq!(
            size_of::<RenderTransform>(),
            36,
            "passed by value to SetCrtcTransform"
        );
        assert_eq!(size_of::<RandrGetCrtcTransformReply>(), 96);
        assert_eq!(
            core::mem::offset_of!(RandrGetCrtcTransformReply, current_transform),
            48
        );
        assert_eq!(
            core::mem::offset_of!(RandrGetCrtcTransformReply, pending_len),
            88
        );
        assert_eq!(size_of::<RandrSetCrtcConfigReply>(), 32);
        assert_eq!(size_of::<RandrCreateModeReply>(), 32);
        assert_eq!(size_of::<RandrListOutputPropertiesReply>(), 32);
        assert_eq!(size_of::<RandrGetOutputPropertyReply>(), 32);
        assert_eq!(size_of::<RandrQueryOutputPropertyReply>(), 32);
        assert_eq!(size_of::<RandrScreenChangeNotifyEvent>(), 32);
        assert_eq!(size_of::<RandrCrtcChange>(), 28);
        assert_eq!(size_of::<RandrOutputChange>(), 28);
        assert_eq!(size_of::<RandrOutputProperty>(), 28);
        assert_eq!(size_of::<RandrNotifyEvent<RandrCrtcChange>>(), 32);
        assert_eq!(size_of::<RandrNotifyEvent<RandrOutputChange>>(), 32);
        assert_eq!(size_of::<RandrNotifyEvent<RandrOutputProperty>>(), 32);
        // Every core event body is exactly 32 wire bytes, which is also what
        // `SendEvent` requires of the ones a client constructs.
        assert_eq!(size_of::<InputEvent>(), 32);
        assert_eq!(size_of::<ConfigureNotifyEvent>(), 28);
        assert_eq!(size_of::<PropertyNotifyEvent>(), 20);
        assert_eq!(size_of::<SelectionRequestEvent>(), 28);
        assert_eq!(
            size_of::<SelectionNotifyEvent>(),
            32,
            "24 on the wire, padded because SendEvent reads 32"
        );
        assert_eq!(size_of::<ClientMessageEvent>(), 32, "SendEvent wants 32");
        assert_eq!(size_of::<FocusEvent>(), 12);
        assert_eq!(size_of::<WindowNotifyEvent>(), 16);
        assert_eq!(
            size_of::<SyntheticWindowNotify>(),
            32,
            "16 on the wire, padded because SendEvent reads 32"
        );
        assert_eq!(size_of::<SelectionClearEvent>(), 16);
        assert_eq!(size_of::<MappingNotifyEvent>(), 8);
        assert_eq!(size_of::<Cookie>(), size_of::<c_uint>());
        // A cookie is passed *by value* and must be exactly one word, or every
        // request is called with the wrong ABI.
        assert_eq!(align_of::<Cookie>(), align_of::<c_uint>());
    }

    #[test]
    fn freeing_a_null_reply_is_a_no_op() {
        // SAFETY: null is the documented degenerate case.
        unsafe { free_reply::<GenericEvent>(ptr::null_mut()) };
    }
}
