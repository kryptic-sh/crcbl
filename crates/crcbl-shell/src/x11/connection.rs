//! The X11 connection wrapper, property helpers, and wire-event decoding.
//!
//! Holds [`Conn`], [`Argb`], and [`read_wire`]; startup extension negotiation
//! lives in [`connect`](super::connect).

use core::ffi::{
    c_int,
    c_void,
};
use core::ptr::{
    self,
    NonNull,
};

use crate::PhysicalSize;
use crate::linux::transfer::TRANSFER_MAX_BYTES;

use super::atoms::Atoms;
use super::ffi::{
    self,
    Connection,
    Lib,
};

/// A 32-bit visual with alpha, and the colormap its windows share.
#[derive(Clone, Copy, Debug)]
pub(super) struct Argb {
    pub(super) visual: u32,
    pub(super) colormap: u32,
}

/// The X connection and everything latched from it at startup.
pub(super) struct Conn {
    pub(super) lib: &'static Lib,
    pub(super) ext: ffi::Ext,
    pub(super) connection: NonNull<Connection>,
    pub(super) fd: c_int,
    /// The screen this connection's `DISPLAY` named.
    pub(super) root: u32,
    pub(super) root_visual: u32,
    pub(super) screen_size: PhysicalSize,
    /// The interned atom table; see [`atoms`](super::atoms).
    pub(super) atoms: Atoms,
    /// Largest payload one `ChangeProperty` may carry, from the setup reply.
    pub(super) max_property_bytes: usize,
    /// RandR's first event number, or `None` when the extension is absent.
    pub(super) randr_event_base: Option<u8>,
    /// XInput's major opcode, or `None`.
    pub(super) xi_opcode: Option<u8>,
    /// libxcb-shape, when the server also has SHAPE 1.1's input shapes; see
    /// [`setup_shape`](Self::setup_shape).
    pub(super) shape: Option<&'static ffi::ShapeLib>,
    /// What a transparent window is made with, when something composites the
    /// screen; see [`setup_argb`](Self::setup_argb).
    pub(super) argb: Option<Argb>,
    /// The GPU the server renders on; see [`dri3_device`](Self::dri3_device).
    pub(super) main_device: Option<u64>,
    /// Whether the server agreed to stop faking a `KeyRelease` in front of
    /// every auto-repeat; see
    /// [`setup_detectable_auto_repeat`](Self::setup_detectable_auto_repeat).
    ///
    /// Read by [`input`](super::input) to decide *how* a repeat is recognized, never whether
    /// one is: the flag on [`ShellEvent::Key`](crate::ShellEvent::Key) is set either way.
    pub(super) detectable_auto_repeat: bool,
}

impl core::fmt::Debug for Conn {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Conn")
            .field("root", &self.root)
            .field("randr", &self.randr_event_base.is_some())
            .field("xinput2", &self.xi_opcode.is_some())
            .finish()
    }
}

impl Conn {
    /// The raw pointer, for the many calls that need it.
    pub(super) fn raw(&self) -> *mut Connection {
        self.connection.as_ptr()
    }

    /// Pushes everything buffered to the server.
    pub(super) fn flush(&self) {
        // SAFETY: the connection is live for this value's lifetime.
        unsafe { (self.lib.flush)(self.raw()) };
    }

    /// A fresh XID.
    pub(super) fn generate_id(&self) -> u32 {
        // SAFETY: the connection is live.
        unsafe { (self.lib.generate_id)(self.raw()) }
    }

    /// Whether the connection has failed.
    ///
    /// libxcb latches the first error and answers every later call with it, so
    /// this is the one check that distinguishes "nothing happened" from "the
    /// server went away" — [`Shell::pump`](crate::Shell::pump) must not spin silently on a dead
    /// socket.
    pub(super) fn has_error(&self) -> Option<String> {
        // SAFETY: the connection is live; `xcb_connection_has_error` is valid
        // on a connection that has already failed, which is the point.
        let code = unsafe { (self.lib.connection_has_error)(self.raw()) };
        if code == 0 {
            return None;
        }
        Some(match code {
            1 => "the connection was closed by the server".to_string(),
            2 => "the server does not support an extension we required".to_string(),
            3 => "out of memory".to_string(),
            4 => "the server hit its request length limit".to_string(),
            5 => "cannot parse the display string".to_string(),
            6 => "cannot open the display".to_string(),
            7 => "the display is invalid".to_string(),
            other => format!("libxcb error {other}"),
        })
    }

    /// Replaces a property with `data`.
    pub(super) fn set_property(
        &self,
        window: u32,
        property: u32,
        type_: u32,
        format: u8,
        data: &[u8],
    ) {
        let elements = match format {
            32 => data.len() / 4,
            16 => data.len() / 2,
            _ => data.len(),
        };
        // SAFETY: the connection and window are live, and `data` outlives the
        // call — libxcb copies it into its request buffer before returning.
        // `elements` is `data.len()` divided by the element width `format`
        // names, which is what `ChangeProperty` counts in.
        unsafe {
            (self.lib.change_property)(
                self.raw(),
                ffi::value::PROP_MODE_REPLACE,
                window,
                property,
                type_,
                format,
                u32::try_from(elements).unwrap_or(u32::MAX),
                data.as_ptr().cast::<c_void>(),
            );
        }
    }

    /// Reads a property in full, following `bytes_after` until it is exhausted.
    ///
    /// Returns `(type, format, bytes)`, or `None` when the property cannot be
    /// read at all: a null reply (the connection failed) or a property larger
    /// than [`TRANSFER_MAX_BYTES`]. A type-less property — one the owner
    /// deleted, which ICCCM's `INCR` protocol uses as its transfer terminator —
    /// answers `Some((0, …))` and is a *value*, not an absence. A property that
    /// exists and is empty answers `Some` with an empty vector — the
    /// distinction [`ClipboardContent`](crate::ClipboardContent) is built on.
    ///
    /// # The size cap is here, not in the caller
    ///
    /// Whoever wrote the property chose how big it is, and following
    /// `bytes_after` to exhaustion means this process allocates whatever a
    /// clipboard owner answered a `ConvertSelection` with — and then copies it
    /// again. [`TRANSFER_MAX_BYTES`] used to be consulted only in
    /// `Read::on_chunk`, which is *after* the bytes are resident, and the
    /// non-`INCR` path had no check at all: one multi-gigabyte property was
    /// enough. A property past the cap reads as **absent**, because a truncated
    /// property is not the property and a caller must not be handed half a
    /// value; the clipboard path turns that into
    /// [`Unavailable`](crate::ClipboardContent::Unavailable), which is the same answer
    /// `on_chunk` gives past the same cap.
    pub(super) fn get_property(&self, window: u32, property: u32) -> Option<(u32, u8, Vec<u8>)> {
        /// Words per `GetProperty`. 4 MiB, which is larger than any chunk a
        /// peer may write (see
        /// [`max_property_bytes`](super::selection::max_property_bytes)) and so
        /// normally reads everything in one request.
        const CHUNK_WORDS: u32 = 1 << 20;

        let mut bytes = Vec::new();
        let mut offset = 0u32;
        let mut type_;
        let mut format;
        loop {
            // SAFETY: the connection and window are live. `AnyPropertyType` is
            // `0`, which asks for whatever type is there rather than filtering.
            let reply = unsafe {
                let cookie = (self.lib.get_property)(
                    self.raw(),
                    0,
                    window,
                    property,
                    0,
                    offset,
                    CHUNK_WORDS,
                );
                (self.lib.get_property_reply)(self.raw(), cookie, ptr::null_mut())
            };
            if reply.is_null() {
                return None;
            }
            // SAFETY: `reply` is a live reply this call owns.
            let (reply_type, reply_format, bytes_after, value) = unsafe {
                let length = (self.lib.get_property_value_length)(reply);
                let data = (self.lib.get_property_value)(reply);
                let value = if length > 0 && !data.is_null() {
                    // SAFETY: libxcb guarantees `length` readable bytes at
                    // `data`, inside the same allocation as `reply`.
                    core::slice::from_raw_parts(data.cast::<u8>(), length as usize).to_vec()
                } else {
                    Vec::new()
                };
                ((*reply).type_, (*reply).format, (*reply).bytes_after, value)
            };
            // SAFETY: `reply` came from libxcb's `malloc` and is freed once.
            unsafe { ffi::free_reply(reply) };

            if reply_type == 0 {
                // A type-less property is not an absence: it is what the owner
                // deleting the property looks like, and ICCCM's `INCR` protocol
                // ends its transfers on exactly this read. `reply_format` is 0
                // for a deleted property, and the accumulated `bytes` are what
                // this loop had read so far.
                return Some((0, reply_format, bytes));
            }
            type_ = reply_type;
            format = reply_format;
            let read = value.len();
            if bytes.len().saturating_add(read) > TRANSFER_MAX_BYTES {
                crcbl_core::log::warn!(
                    "property {property} on window {window:#x} is larger than \
                     {} bytes; treating it as absent",
                    TRANSFER_MAX_BYTES
                );
                return None;
            }
            bytes.extend_from_slice(&value);
            if bytes_after == 0 || read == 0 {
                break;
            }
            offset += u32::try_from(read / 4).unwrap_or(0).max(1);
        }
        Some((type_, format, bytes))
    }

    /// Deletes a property, ignoring the case where it was not there.
    pub(super) fn delete_property(&self, window: u32, property: u32) {
        // SAFETY: the connection is live; deleting an absent property is a
        // no-op on the server rather than an error.
        unsafe { (self.lib.delete_property)(self.raw(), window, property) };
    }

    /// A property read as a list of 32-bit words.
    pub(super) fn get_property_words(&self, window: u32, property: u32) -> Vec<u32> {
        let Some((_, format, bytes)) = self.get_property(window, property) else {
            return Vec::new();
        };
        if format != 32 {
            return Vec::new();
        }
        bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|word| u32::from_ne_bytes([word[0], word[1], word[2], word[3]]))
            .collect()
    }

    /// Sends a 32-byte event to `window`.
    ///
    /// `xcb_send_event` reads exactly 32 bytes from the pointer whatever it is
    /// given, and this module also defines 28- and 12-byte wire structs, so the
    /// requirement is enforced *structurally* rather than by a comment: the
    /// `const` block below is evaluated at monomorphisation and fails the build
    /// for any other `T`. A remark in a SAFETY comment could not have.
    pub(super) fn send_event<T>(&self, window: u32, mask: u32, event: &T) {
        const {
            assert!(
                size_of::<T>() == 32,
                "xcb_send_event always reads 32 bytes, so the event must be exactly that large"
            );
        }
        // SAFETY: the connection and window are live, and `T` is 32 bytes by
        // the assertion above, so the 32 bytes libxcb reads are all inside
        // `event`.
        unsafe {
            (self.lib.send_event)(
                self.raw(),
                0,
                window,
                mask,
                ptr::from_ref(event).cast::<core::ffi::c_char>(),
            );
        }
    }
}

/// Reinterprets an event's bytes as a wire struct.
///
/// `None` when `raw` is shorter than `T`. That is meant never to happen —
/// libxcb delivers events of at least 32 bytes and every `T` read through this
/// is no larger, which [`ffi`]'s size assertions pin down — but "cannot happen"
/// is not a safety argument. The three byte-identical copies this replaces
/// copied `size_of::<T>().min(raw.len())` bytes and then called
/// `assume_init()`, so a short slice left the tail of `T` uninitialised, and
/// reading uninitialised memory is undefined *regardless* of every bit pattern
/// of `T` being valid. A short slice is now an outcome the caller handles.
///
/// A copy rather than a cast, because an event buffer is a `Vec<u8>` with no
/// alignment guarantee and reading a `u32` through a misaligned reference is
/// undefined even on x86.
pub(super) fn read_wire<T: Copy>(raw: &[u8]) -> Option<T> {
    if raw.len() < size_of::<T>() {
        crcbl_core::log::debug!(
            "an X11 event of {} bytes is too short for a {}-byte wire struct",
            raw.len(),
            size_of::<T>()
        );
        return None;
    }
    let mut value = core::mem::MaybeUninit::<T>::uninit();
    // SAFETY: `T` is a `#[repr(C)]` wire struct of plain integers, so every bit
    // pattern is valid; `raw` is at least `size_of::<T>()` bytes by the check
    // above, so the whole of `value` is written before it is read; and the
    // destination is a fresh local, so the copy cannot overlap.
    unsafe {
        core::ptr::copy_nonoverlapping(
            raw.as_ptr(),
            value.as_mut_ptr().cast::<u8>(),
            size_of::<T>(),
        );
        Some(value.assume_init())
    }
}
