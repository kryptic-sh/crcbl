//! Asking the session to make **this** process frontmost.
//!
//! # Decision: this is a harness, so it is not in `src/appkit/`
//!
//! `tests/win32_e2e.rs`'s `desktop::take_foreground` states the rule for the
//! other platform and it is the same rule here: **a game does not get to
//! steal the focus.** A backend that knew how to force itself frontmost is a
//! backend that could do it to a user mid-sentence, so
//! `appkit::app::activate` does the polite thing — `-[NSApp activate]` where
//! it exists, `activateIgnoringOtherApps:` before that — and stops. What is
//! here is what an automated harness does to arrange a precondition a human
//! would have arranged by clicking on the window, and it belongs on this side
//! of the seam for exactly that reason.
//!
//! # Why `NSRunningApplication` and not more of what the backend already did
//!
//! The backend's own activation runs on every `open()` and the runner still
//! reported `app_active: false`. On macOS 14 `-[NSApplication activate]` is
//! *cooperative*: it asks, and an application that is not entitled to
//! interrupt whatever is frontmost does not get to. `respondsToSelector:`
//! finds that selector on any modern system, so the backend takes that branch
//! and never reaches the forceful one.
//!
//! `-[NSRunningApplication activateWithOptions:]` is the lever from the other
//! side — the process object rather than the application object — and
//! `NSApplicationActivateIgnoringOtherApps` is the bit that says "do it
//! anyway". Both spellings are deprecated as of macOS 14 and neither is
//! removed; deprecated is a compiler diagnostic in Objective-C and nothing at
//! all across `objc_msgSend`. The legacy `activateIgnoringOtherApps:` is sent
//! as well, because it is the branch the backend skips and it costs one
//! message.
//!
//! **Every selector is checked with `respondsToSelector:` first.** Sending
//! one a system does not have is a crash, not a graceful nothing, and this
//! crate has no deployment target to reason from — the same discipline
//! `appkit::ffi::responds_to` exists for.
//!
//! # Hand-written FFI rather than the backend's
//!
//! `crcbl_shell::appkit::ffi` is `pub(crate)`, rightly, and
//! [`quartz`](super::quartz) gives the argument in full: a harness that drove
//! the backend through the backend's own ABI declarations would be grading its
//! own homework. So this declares the three runtime entry points it needs and
//! transmutes `objc_msgSend` per call site, which is the only form of the call
//! that is correct on `aarch64-apple-darwin` — see [`msg_send`].

// -----------------------------------------------------------------------
// M5: the activation a harness may arrange and a backend may not
// -----------------------------------------------------------------------

use core::ffi::{
    CStr,
    c_char,
    c_void,
};

/// Any Objective-C object pointer: `id`, and also `Class`.
type Id = *mut c_void;
/// `SEL`.
type Sel = *const c_void;
/// `BOOL`, as `i8`: it is `signed char` on x86_64 and `_Bool` on arm64,
/// and only the second has exactly two valid bit patterns — so reading
/// one straight into a Rust `bool` would be undefined behaviour the day
/// a method answered `2`.
type ObjcBool = i8;

/// `NSApplicationActivateAllWindows` — bring this process's other
/// windows up with it, rather than only the frontmost one.
const ACTIVATE_ALL_WINDOWS: usize = 1 << 0;
/// `NSApplicationActivateIgnoringOtherApps` — the bit that makes this a
/// harness's call and not a well-behaved application's.
const ACTIVATE_IGNORING_OTHER_APPS: usize = 1 << 1;

#[link(name = "objc")]
unsafe extern "C" {
    fn objc_getClass(name: *const c_char) -> Id;
    fn sel_registerName(name: *const c_char) -> Sel;
    /// The dispatch trampoline. **Never called through this
    /// declaration** — see [`msg_send`].
    fn objc_msgSend();
    fn objc_autoreleasePoolPush() -> *mut c_void;
    fn objc_autoreleasePoolPop(pool: *mut c_void);
}

/// A scope in which autoreleased objects are valid.
///
/// **`+[NSRunningApplication currentApplication]` returns an
/// autoreleased object**, and [`ask`] is called once per turn of a poll
/// that can run for the whole deadline. With no pool the runtime logs
/// `autoreleased with no pool in place — just leaking` and does exactly
/// that, several hundred times, which buries the session's own narrative
/// in the one log a reader has. The backend's `appkit::ffi::Pool` is
/// `pub(crate)` and this is a harness, so this is the same two runtime
/// calls declared here.
struct Pool(*mut c_void);

impl Pool {
    /// Pushes a pool, popped by [`Drop`] in the reverse order.
    fn push() -> Self {
        // SAFETY: the runtime's own pool stack; the token is opaque and
        // is handed back unmodified in `drop`.
        Self(unsafe { objc_autoreleasePoolPush() })
    }
}

impl Drop for Pool {
    fn drop(&mut self) {
        // SAFETY: `self.0` is the token this pool pushed and has not
        // been popped before. Rust's drop order gives the nesting the
        // runtime requires.
        unsafe { objc_autoreleasePoolPop(self.0) };
    }
}

/// `objc_msgSend`, transmuted to the exact signature of the method being
/// sent.
///
/// **There is no variadic ABI to declare it with on
/// `aarch64-apple-darwin`.** Apple's arm64 convention passes variadic
/// arguments on the stack and ordinary ones in registers, and
/// `objc_msgSend` is a trampoline that must be called with the signature
/// of the method it dispatches to, so that every argument is already in
/// the register the implementation reads it from. Declaring it
/// `fn(Id, Sel, ...)` compiles, links, runs, and hands the method
/// whatever happened to be lying in that register. The same hazard
/// [`quartz`](super::quartz) documents for
/// `CGEventCreateScrollWheelEvent`, arriving through the runtime instead.
///
/// # Safety
///
/// `F` must be a function pointer type whose signature is exactly the
/// receiver, the selector, the method's arguments and its return type.
unsafe fn msg_send<F: Copy>() -> F {
    assert!(
        size_of::<F>() == size_of::<*const c_void>(),
        "msg_send's type parameter must be a function pointer"
    );
    // SAFETY: `F` is a function pointer of pointer size, asserted above,
    // and the value copied into it is the address of a real function.
    // The caller carries the obligation that the signature matches.
    unsafe { core::mem::transmute_copy(&(objc_msgSend as *const c_void)) }
}

/// The selector for `name`, interned by the runtime.
fn sel(name: &CStr) -> Sel {
    // SAFETY: a NUL-terminated C string that outlives the call; the
    // result is a pointer into the runtime's own table.
    unsafe { sel_registerName(name.as_ptr()) }
}

/// Whether `receiver` implements `selector`.
///
/// # Safety
///
/// `receiver` must be a live object; every object answers this.
unsafe fn responds_to(receiver: Id, selector: Sel) -> bool {
    // SAFETY: `respondsToSelector:` is on `NSObject`, so every object
    // implements it with this signature.
    let send: unsafe extern "C" fn(Id, Sel, Sel) -> ObjcBool = unsafe { msg_send() };
    unsafe { send(receiver, sel(c"respondsToSelector:"), selector) != 0 }
}

/// Pulls both levers once, and answers whether
/// `activateWithOptions:` said yes.
///
/// **That answer is not the judgment** and no caller should treat it as
/// one: a method returning `YES` is not the session having activated
/// anything. `take_activation` reads `-[NSApp isActive]` afterwards
/// instead, exactly as the Win32 suite judges `take_foreground` by
/// `GetForegroundWindow`. What the return value is good for is telling
/// "this system has no such lever" apart from "the lever was pulled and
/// nothing moved", which are different findings and would otherwise both
/// arrive as a timeout.
#[must_use]
pub fn ask() -> bool {
    let _pool = Pool::push();
    // SAFETY: every call below is a class lookup, a `respondsToSelector:`
    // or a message whose signature is written at its own call site.
    // `currentApplication` and `sharedApplication` are class methods
    // returning objects the runtime owns for the life of the process,
    // and each is null-checked before anything is sent to it.
    unsafe {
        let running = objc_getClass(c"NSRunningApplication".as_ptr());
        let application = objc_getClass(c"NSApplication".as_ptr());
        if running.is_null() || application.is_null() {
            return false;
        }
        let class_method: unsafe extern "C" fn(Id, Sel) -> Id = msg_send();

        // The legacy, forceful spelling on `NSApp`. The backend skips
        // this branch on any system new enough to have `activate`, so
        // sending it here is not a repeat of what `open()` already did.
        let app = class_method(application, sel(c"sharedApplication"));
        let ignoring = sel(c"activateIgnoringOtherApps:");
        if !app.is_null() && responds_to(app, ignoring) {
            let send: unsafe extern "C" fn(Id, Sel, ObjcBool) = msg_send();
            send(app, ignoring, 1);
        }

        // And the process object's own, which is the lever this module
        // exists for.
        let current = class_method(running, sel(c"currentApplication"));
        let with_options = sel(c"activateWithOptions:");
        if current.is_null() || !responds_to(current, with_options) {
            return false;
        }
        let activate: unsafe extern "C" fn(Id, Sel, usize) -> ObjcBool = msg_send();
        activate(
            current,
            with_options,
            ACTIVATE_ALL_WINDOWS | ACTIVATE_IGNORING_OTHER_APPS,
        ) != 0
    }
}
