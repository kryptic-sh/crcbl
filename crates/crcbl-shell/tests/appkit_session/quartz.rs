//! The CoreGraphics surface a *harness* needs, as distinct from the
//! backend's.
//!
//! Hand-written here rather than borrowed from `crcbl_shell::appkit::ffi`,
//! which is `pub(crate)` — and rightly so, on the same grounds
//! `tests/win32_e2e.rs` gives for its own `user32` table: a test that drove
//! the backend through the backend's own ABI declarations would be grading
//! its own homework. These are the calls somebody else's input device makes.
//!
//! # Decision: posted from this process, and that is still "from outside"
//!
//! The Win32 suite injects from a **second process** because `SendInput`
//! from the thread that owns the window is the one arrangement that proves
//! nothing about the message queue. That argument does not transfer.
//! `CGEventPost` does not put an event in this process's queue: it hands it
//! to the **window server**, which decides who is frontmost, builds the
//! `NSEvent`, and delivers it to the application's run loop — so the event
//! re-enters through `nextEventMatchingMask:` exactly as a keyboard's would,
//! whoever posted it. A second process would add a TCC surface (synthetic
//! events *to another application* are unambiguously gated) and one more
//! binary built on three platforms that cannot use it, and would buy nothing
//! this does not already have.

// -----------------------------------------------------------------------
// The Quartz event stream, which is the only way in from outside
// -----------------------------------------------------------------------

use core::ffi::c_void;

/// `CGEventRef`.
type EventRef = *mut c_void;

/// `CGPoint`, in Quartz's global space: **Y down** from the top-left of
/// the primary display, which is the space this seam already uses and
/// the opposite of AppKit's.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point {
    /// Rightwards from the primary display's left edge.
    pub x: f64,
    /// **Downwards** from the primary display's top edge.
    pub y: f64,
}

/// `kCGHIDEventTap` — inject where a device would, ahead of everything
/// that filters the session's input.
const HID_TAP: u32 = 0;
/// `kCGEventLeftMouseDown`.
const LEFT_DOWN: u32 = 1;
/// `kCGEventLeftMouseUp`.
const LEFT_UP: u32 = 2;
/// `kCGEventMouseMoved`.
const MOUSE_MOVED: u32 = 5;
/// `kCGMouseButtonLeft`.
const BUTTON_LEFT: u32 = 0;

// The `CGEventField` numbers this harness sets. **Every one of them is
// zero on an event `CGEventCreateMouseEvent` just built**, which is the
// whole reason they are here: that function places an event at an
// absolute location and computes nothing else about it.

/// `kCGMouseEventClickState` — which click of a multiple-click this is.
///
/// **Not read by this seam**, which takes the button from
/// `buttonNumber` alone, so nothing asserted here depends on it. Set
/// anyway because a press whose click state is zero is not what a real
/// click looks like, and AppKit is entitled to act on that rather than
/// on nothing — which would be a defect of the harness reported as one
/// of the backend.
const MOUSE_CLICK_STATE: u32 = 1;
/// `kCGMouseEventDeltaX`.
const MOUSE_DELTA_X: u32 = 4;
/// `kCGMouseEventDeltaY`.
const MOUSE_DELTA_Y: u32 = 5;
/// `kCGScrollEventUnitLine` — a wheel notch rather than a trackpad's
/// pixels, which is what decides `ScrollDelta::Lines` at the far end.
const UNIT_LINE: u32 = 1;

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGEventCreate(source: *mut c_void) -> EventRef;
    fn CGEventGetLocation(event: EventRef) -> Point;
    fn CGEventCreateKeyboardEvent(source: *mut c_void, keycode: u16, down: bool) -> EventRef;
    fn CGEventCreateMouseEvent(source: *mut c_void, kind: u32, at: Point, button: u32) -> EventRef;
    /// **Partly variadic, and the boundary is the whole point.** The C
    /// signature is:
    ///
    /// ```c
    /// CGEventRef CGEventCreateScrollWheelEvent(CGEventSourceRef source,
    ///                                          CGScrollEventUnit units,
    ///                                          CGWheelCount wheelCount,
    ///                                          int32_t wheel1, ...);
    /// ```
    ///
    /// **`wheel1` is a named parameter.** Only `wheel2` and `wheel3` are
    /// variadic, and getting that boundary wrong is not a diagnostic —
    /// it is a wrong-register read at run time. On
    /// `aarch64-apple-darwin` — the runner's architecture and every
    /// Mac's since 2020 — variadic arguments go on the **stack** while
    /// named ones go in registers, so declaring `wheel1` inside the
    /// variadic list puts the amount on the stack while the callee reads
    /// it from `w3`.
    ///
    /// That is not hypothetical: this was declared with `...` starting
    /// one parameter too early, and the macOS run scrolled by whatever
    /// happened to be in that register, which was **zero** —
    /// `a notch of one line is not zero lines`. The previous comment here
    /// described this exact hazard and then committed it, which is the
    /// part worth remembering: `appkit::ffi` documents it at length for
    /// `objc_msgSend` and everybody was watching the Objective-C
    /// dispatch, while the defect arrived through a plain C function
    /// nobody had counted the parameters of.
    ///
    /// Posting one axis means the variadic list is **empty**, which the
    /// declaration still has to say correctly — an empty list is not the
    /// same as no list.
    fn CGEventCreateScrollWheelEvent(
        source: *mut c_void,
        units: u32,
        wheels: u32,
        wheel1: i32,
        ...
    ) -> EventRef;
    fn CGEventPost(tap: u32, event: EventRef);
    /// Sets one integer-valued field on an event before it is posted.
    ///
    /// The only way to put a **relative delta** on a synthesized mouse
    /// move: `CGEventCreateMouseEvent` takes an absolute location and
    /// leaves `kCGMouseEventDeltaX`/`Y` at zero, and `-[NSEvent deltaX]`
    /// reads exactly those fields.
    fn CGEventSetIntegerValueField(event: EventRef, field: u32, value: i64);
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(object: *mut c_void);
}

/// Where the cursor is, in Quartz's global space.
///
/// Read through an event rather than through `NSEvent`'s
/// `mouseLocation`, so that no part of this file is in AppKit's Y-up
/// space: mixing the two is the mistake `appkit::geometry` exists to
/// prevent, and a harness that made it would be reporting the backend's
/// coordinate handling as broken while its own arithmetic was.
#[must_use]
pub fn cursor() -> Point {
    // SAFETY: a null source asks for an event stamped with the current
    // state; the result is a live `CGEventRef` this function owns and
    // releases, and `CGEventGetLocation` only reads it.
    unsafe {
        let event = CGEventCreate(core::ptr::null_mut());
        if event.is_null() {
            return Point::default();
        }
        let at = CGEventGetLocation(event);
        CFRelease(event);
        at
    }
}

/// Presses and releases one key by its `kVK_*` code.
///
/// Two events rather than one, and in that order: an injected key
/// describes a **transition**, which the Windows half of P5C paid a CI
/// round trip to learn — a second down for a key already held produces
/// no event at all, so a press that is never released leaves the session
/// with a stuck modifier for the next test.
pub fn tap_key(keycode: u16) {
    key(keycode, true);
    key(keycode, false);
}

/// One key edge.
///
/// **The one field this leaves at its default is the right one.**
/// `kCGKeyboardEventAutorepeat` is zero on a freshly built event and
/// `-[NSEvent isARepeat]` reads it, which is what
/// [`injected_input`](super::input::injected_input) asserts about the first
/// press — so the default is the value under test rather than an
/// oversight. Checked when the mouse delta turned out not to be.
fn key(keycode: u16, down: bool) {
    // SAFETY: a null source is the documented "no particular source";
    // the event is live, posted, and released exactly once here.
    unsafe {
        let event = CGEventCreateKeyboardEvent(core::ptr::null_mut(), keycode, down);
        if event.is_null() {
            return;
        }
        CGEventPost(HID_TAP, event);
        CFRelease(event);
    }
}

/// Moves the cursor to a point in Quartz's global space, carrying **no**
/// relative delta.
///
/// Which is honest rather than convenient: the event genuinely says the
/// pointer did not travel, and this is used to ask where the pointer is
/// rather than to claim it moved. [`move_mouse_by`] is the one that
/// makes a claim about travel.
pub fn move_mouse(x: f64, y: f64) {
    mouse(MOUSE_MOVED, Point { x, y }, &[]);
}

/// Moves the cursor `delta` from `from`, and **says so on the event**.
///
/// # `CGEventCreateMouseEvent` does not compute a delta, and that cost a round trip
///
/// It places an event at an absolute location and leaves
/// `kCGMouseEventDeltaX`/`Y` at zero. `-[NSEvent deltaX]` reads exactly
/// those fields, so a backend passing them through faithfully — which
/// `appkit::view` does, straight into `raw_delta` — reports the zero it
/// was handed. The first run to reach this asserted the delta was
/// positive in both axes and got `(0.0, 0.0)`.
///
/// **The assertion was checking a value this harness had never
/// supplied**, so it could only ever have passed by accident, from some
/// unrelated movement on the runner's desk. Setting the field turns it
/// into a real check: the window server is told a known delta, and the
/// seam can be held to reporting *that* rather than merely something
/// non-zero.
pub fn move_mouse_by(from: Point, delta: (i64, i64)) {
    let at = Point {
        x: from.x + delta.0 as f64,
        y: from.y + delta.1 as f64,
    };
    mouse(
        MOUSE_MOVED,
        at,
        &[(MOUSE_DELTA_X, delta.0), (MOUSE_DELTA_Y, delta.1)],
    );
}

/// A press and its release, both at the same point, each carrying a
/// click state of one.
pub fn click(x: f64, y: f64) {
    let at = Point { x, y };
    let single = &[(MOUSE_CLICK_STATE, 1)];
    mouse(LEFT_DOWN, at, single);
    mouse(LEFT_UP, at, single);
}

/// One mouse event, with `fields` set on it before it is posted.
fn mouse(kind: u32, at: Point, fields: &[(u32, i64)]) {
    // SAFETY: as in `key`; `at` is a `CGPoint` passed by value, and each
    // entry of `fields` is a documented `CGEventField` of a mouse event
    // set on the live event before it is posted.
    unsafe {
        let event = CGEventCreateMouseEvent(core::ptr::null_mut(), kind, at, BUTTON_LEFT);
        if event.is_null() {
            return;
        }
        for (field, value) in fields {
            CGEventSetIntegerValueField(event, *field, *value);
        }
        CGEventPost(HID_TAP, event);
        CFRelease(event);
    }
}

/// Scrolls `lines` notches on the vertical axis.
///
/// **Nothing here rests on a default.** The unit is an argument of the
/// constructor rather than a field left unset, and it is the whole of
/// what decides `hasPreciseScrollingDeltas` at the far end and therefore
/// `ScrollDelta::Lines` against `Pixels`; the per-axis amount is the
/// variadic argument below. Checked alongside the mouse delta, which did
/// rest on one.
pub fn scroll_lines(lines: i32) {
    // SAFETY: as in `key`. `wheels: 1` promises exactly one axis, so
    // `lines` is `wheel1` — the last **named** parameter — and the
    // variadic list is empty, which is what one axis means. Passing it
    // as `i32` is the declaration's `int32_t` rather than a widened
    // integer literal.
    unsafe {
        let event = CGEventCreateScrollWheelEvent(core::ptr::null_mut(), UNIT_LINE, 1, lines);
        if event.is_null() {
            return;
        }
        CGEventPost(HID_TAP, event);
        CFRelease(event);
    }
}
