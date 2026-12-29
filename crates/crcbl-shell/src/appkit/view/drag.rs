//! Drag-and-drop (`NSDraggingDestination`) callbacks and helpers for `CrcblView`.

use std::path::PathBuf;

use super::super::app;
use super::super::events::RawEvent;
use super::super::ffi::{
    self,
    Id,
    NSPoint,
    NSUInteger,
    ObjcBool,
    Sel,
    YES,
};
use super::super::pasteboard;
use super::{
    delegate_of,
    window_of,
};

/// `-[NSDraggingInfo draggingLocation]`, in AppKit's window space with Y **up**
/// — the same space `locationInWindow` is in, and converted the same way.
///
/// # Safety
///
/// `sender` must be a live object conforming to `NSDraggingInfo`.
unsafe fn dragging_location(sender: Id) -> NSPoint {
    // SAFETY: an `NSPoint` is 16 bytes and comes back in registers on both
    // ABIs, so this is `msg_send` and never `msg_send_stret`.
    let send: unsafe extern "C" fn(Id, Sel) -> NSPoint = unsafe { ffi::msg_send() };
    unsafe { send(sender, ffi::sel(c"draggingLocation")) }
}

/// `draggingEntered:` and `draggingUpdated:` — **`NSDragOperationCopy`, with no
/// inspection of what is being dragged.**
///
/// That is not laziness, it is what `registerForDraggedTypes:` already
/// guarantees: **AppKit sends no `NSDraggingDestination` message at all for a
/// drag that carries none of the registered types**, and this backend registers
/// exactly [`FILE_URL`](super::super::pasteboard::FILE_URL). So a drag that reaches
/// here has a file URL on it, and re-deriving that from the pasteboard would be
/// asking a question the system has already answered — while getting it wrong
/// would show a "no drop" cursor over a file this backend can perfectly well
/// accept.
///
/// Both selectors share this implementation because the answers must agree:
/// AppKit reuses `draggingEntered:`'s value only while `draggingUpdated:` is
/// absent, and a destination that accepted on entry and refused on the next
/// mouse movement is one whose drop cursor flickers.
///
/// # Safety
///
/// Called only by AppKit, on an instance of the class built by `super::view_class`.
pub(super) unsafe extern "C" fn dragging_entered(_view: Id, _cmd: Sel, _sender: Id) -> NSUInteger {
    ffi::value::DRAG_OPERATION_COPY
}

/// `prepareForDragOperation:` — **`YES`**.
///
/// The last chance to refuse before the drop happens, and there is nothing left
/// to refuse on: whether the pasteboard yields a usable path is decided in
/// [`perform_drag_operation`], which is where the answer can also be *reported*.
/// Implemented rather than left out because a `NO` from the default is the
/// difference between a drop that does nothing and a drop that is delivered,
/// and inheriting an answer from `NSView` is not something to leave to a
/// release note.
///
/// # Safety
///
/// Called only by AppKit, on an instance of the class built by `super::view_class`.
pub(super) unsafe extern "C" fn prepare_for_drag_operation(
    _view: Id,
    _cmd: Sel,
    _sender: Id,
) -> ObjcBool {
    YES
}

/// `performDragOperation:` — **the drop itself.**
///
/// The paths are read *here*, in the callback, for the reason the Win32
/// backend's window procedure reads its `HDROP` there: the dragging pasteboard
/// belongs to the drag and is not valid after this returns. That produces the
/// one thing a [`RawEvent`] cannot carry — a `Vec<PathBuf>` in a [`Copy`] enum —
/// so the payload goes into a queue of its own on [`Shared`](super::super::app::Shared)
/// and the raw event is a **marker** that keeps the drop in its place in the
/// event stream, exactly as a text commit's string does.
///
/// The payload is pushed **before** the marker, so that a marker is never in
/// the queue with nothing behind it.
///
/// A drag with no local file on it — a URL from a browser, a remote
/// `file://host/…` — answers `NO`: nothing was accepted, and saying otherwise
/// would leave the source believing a copy happened.
///
/// # Safety
///
/// Called only by AppKit, on an instance of the class built by `super::view_class`.
pub(super) unsafe extern "C" fn perform_drag_operation(
    view: Id,
    _cmd: Sel,
    sender: Id,
) -> ObjcBool {
    // SAFETY: AppKit passes a live object conforming to `NSDraggingInfo`; the
    // pasteboard it answers is autoreleased into the pool `pump` holds.
    let pasteboard = unsafe { ffi::msg(sender, ffi::sel(c"draggingPasteboard")) };
    if pasteboard.is_null() {
        return ffi::NO;
    }
    // SAFETY: a live `NSPasteboard`, on the main thread with a pool in scope.
    let paths: Vec<PathBuf> = unsafe { pasteboard::file_urls(pasteboard) }
        .iter()
        .filter_map(|url| pasteboard::path_from_file_url(url))
        .collect();
    if paths.is_empty() {
        return ffi::NO;
    }
    // SAFETY: a live view.
    let window = unsafe { window_of(view) };
    if window.is_null() {
        return ffi::NO;
    }
    // SAFETY: as above.
    let delegate = unsafe { delegate_of(view) };
    if app::with_shared(delegate, |shared| shared.push_drop(window as usize, paths)).is_none() {
        // The window's delegate has already been cleared, so there is no shell
        // left to deliver this to — see `delegate_of`.
        return ffi::NO;
    }
    // SAFETY: takes nothing and returns a `CFTimeInterval`. A drag carries no
    // `NSEvent` and therefore no timestamp of its own, and this is the same
    // clock `-[NSEvent timestamp]` is measured against — see
    // [`TimeBase`](super::super::TimeBase), which is why a reading of *this* clock and
    // not of `systemUptime` is the one that rebases correctly.
    let seconds = unsafe { ffi::CACurrentMediaTime() };
    app::record(
        delegate,
        RawEvent::FilesDropped {
            window: window as usize,
            // SAFETY: a live `NSDraggingInfo`.
            location: unsafe { dragging_location(sender) },
            seconds,
        },
    );
    YES
}

/// Turns a view's file drops on, which is the whole of
/// [`WindowDesc::accept_drops`](crate::WindowDesc::accept_drops) here.
///
/// **The gate is the system's.** No `NSDraggingDestination` message is
/// delivered to a view that has not registered — the same strength of gate as
/// Win32's `WS_EX_ACCEPTFILES`, and stronger than Wayland's, where the backend
/// has to record the refusal itself and answer `accept(null)`. The shell checks
/// the descriptor's flag again when it translates a drop, for the case the
/// system cannot cover: registration is a property of a *view*, and anything in
/// the process could register ours.
///
/// Only [`FILE_URL`](super::super::pasteboard::FILE_URL) is asked for, because that is
/// the only type this backend can turn into a
/// [`DroppedFile`](crate::ShellEvent::DroppedFile). Registering for more would
/// mean accepting drags this view then refuses at `performDragOperation:`,
/// which shows the user a copy cursor over something that will not drop.
///
/// # Safety
///
/// `view` must be a live `NSView`, on the main thread, with an autorelease pool
/// in scope.
pub(in super::super) unsafe fn register_dragged_types(view: Id) {
    let Some(class) = ffi::class(c"NSArray") else {
        crcbl_core::log::warn!(
            "the Objective-C runtime has no NSArray; this window cannot register for file \
             drops and will receive none"
        );
        return;
    };
    // SAFETY: an autoreleased string, valid for the caller's pool. `None` is a
    // type identifier with an interior NUL, which this constant is not.
    let Some(kind) = (unsafe { ffi::nsstring(pasteboard::FILE_URL) }) else {
        crcbl_core::log::warn!("the dragged-type identifier could not be made into an NSString");
        return;
    };
    // SAFETY: `arrayWithObject:` returns an autoreleased array holding the type,
    // and `registerForDraggedTypes:` copies the list it is given.
    unsafe {
        let types = ffi::msg1(class, ffi::sel(c"arrayWithObject:"), kind);
        ffi::msg1_void(view, ffi::sel(c"registerForDraggedTypes:"), types);
    }
}
