//! The window delegate class, its objects, and which [`Shared`] each one
//! records into.

use core::ffi::CStr;
use core::ptr;
use std::cell::RefCell;
use std::sync::OnceLock;

use crate::{
    ShellBackend,
    ShellError,
};

use super::super::events::RawEvent;
use super::super::ffi::{
    self,
    Class,
    Id,
    Imp,
    ObjcBool,
    Sel,
};
use super::Shared;

// ---------------------------------------------------------------------------
// The delegate → shell mapping
// ---------------------------------------------------------------------------

thread_local! {
    /// Which [`Shared`] each live delegate object belongs to.
    ///
    /// # Decision: a Rust-side table, not an Objective-C instance variable
    ///
    /// The obvious shape is the Win32 one — a pointer in the object, read back
    /// in the callback — and on this runtime that means `class_addIvar` plus
    /// `ivar_getOffset` plus pointer arithmetic into the middle of an
    /// Objective-C object. That is three chances to be wrong by a word, and
    /// being wrong by a word corrupts the object rather than failing; **none of
    /// it can be run, let alone falsified, from the machine this backend was
    /// written on.**
    ///
    /// A thread-local table is safe Rust with the same lifetime story and one
    /// extra lookup on a path that runs a handful of times per frame. It is
    /// thread-local rather than static because everything here is main-thread
    /// only, which makes the affinity the mechanism rather than a comment.
    ///
    /// The entries are raw pointers into [`Rc`](std::rc::Rc)-owned allocations
    /// the shell holds; [`Delegate::drop`] removes the entry before the shell
    /// drops the `Rc`, which is the whole soundness argument and is the same one
    /// `win32::shell`'s `GWLP_USERDATA` makes.
    static DELEGATES: RefCell<Vec<(usize, *const Shared)>> = const { RefCell::new(Vec::new()) };
}

/// Runs `read` against whichever [`Shared`] owns `delegate`.
///
/// A delegate this process does not know about answers `None` rather than being
/// an error: AppKit can deliver a notification queued before [`Delegate::drop`]
/// removed the entry, and there is nothing left to tell. A `nil` delegate — a
/// window whose delegate was cleared on the way out — is the same case and takes
/// the same path.
///
/// The table lookup finishes **before** `read` runs, so a callback that reaches
/// back into AppKit and re-enters this cannot deadlock on the borrow.
pub(in super::super) fn with_shared<R>(delegate: Id, read: impl FnOnce(&Shared) -> R) -> Option<R> {
    let shared = DELEGATES.with_borrow(|table| {
        table
            .iter()
            .find(|(known, _)| *known == delegate as usize)
            .map(|(_, shared)| *shared)
    })?;
    // SAFETY: the pointer was registered by `Delegate::new` from an `Rc` the
    // shell owns, and `Delegate::drop` removes it before that `Rc` is dropped —
    // so a pointer still in the table names a live `Shared`. The borrow above
    // has already been released, so this cannot re-enter the table.
    Some(read(unsafe { &*shared }))
}

/// Records `event` against whichever shell owns `delegate`.
pub(in super::super) fn record(delegate: Id, event: RawEvent) {
    with_shared(delegate, |shared| shared.push(event));
}

/// The `NSWindow *` a delegate notification is about, as the integer the queue
/// matches on.
///
/// # Safety
///
/// `notification` must be a live `NSNotification` or `nil`.
unsafe fn notified_window(notification: Id) -> usize {
    if notification.is_null() {
        return 0;
    }
    // SAFETY: every `NSNotification` answers `object`, and for the window
    // notifications this backend observes it is the `NSWindow`.
    unsafe { ffi::msg(notification, ffi::sel(c"object")) as usize }
}

// The delegate methods. Each is installed by `delegate_class` with the type
// encoding beside it, each does the least it can, and none of them touches the
// shell — see `super::super::events` for the whole argument.

/// `windowShouldClose:` — **answers `NO`, always.**
///
/// The seam makes closing a *question*: a
/// [`CloseRequested`](crate::ShellEvent::CloseRequested) is delivered and the
/// window stays open until
/// [`reply_close_request`](crate::Shell::reply_close_request) says otherwise.
/// Returning `YES` here would let AppKit close the window before anyone could
/// ask about unsaved work, which is the same interception the Win32 backend
/// performs by not passing `WM_CLOSE` to `DefWindowProc`.
///
/// # Safety
///
/// Called only by AppKit, with a delegate this module created.
unsafe extern "C" fn window_should_close(delegate: Id, _cmd: Sel, sender: Id) -> ObjcBool {
    record(
        delegate,
        RawEvent::CloseRequested {
            window: sender as usize,
        },
    );
    ffi::NO
}

/// `windowDidResize:`.
///
/// # Safety
///
/// Called only by AppKit, with a delegate this module created.
unsafe extern "C" fn window_did_resize(delegate: Id, _cmd: Sel, notification: Id) {
    // SAFETY: AppKit passes a live `NSNotification`.
    let window = unsafe { notified_window(notification) };
    record(delegate, RawEvent::Resized { window });
}

/// `windowDidChangeBackingProperties:` — a new `backingScaleFactor`, or a new
/// colour space.
///
/// # Safety
///
/// Called only by AppKit, with a delegate this module created.
unsafe extern "C" fn window_did_change_backing(delegate: Id, _cmd: Sel, notification: Id) {
    // SAFETY: AppKit passes a live `NSNotification`.
    let window = unsafe { notified_window(notification) };
    record(delegate, RawEvent::BackingChanged { window });
    // The scale change is published *before* the resize it comes with, and the
    // resize is what carries the new extent — so both are recorded, and
    // `translate` emits them in that order.
    record(delegate, RawEvent::Resized { window });
}

/// `windowDidChangeScreen:` — dragged onto another display.
///
/// # Safety
///
/// Called only by AppKit, with a delegate this module created.
unsafe extern "C" fn window_did_change_screen(delegate: Id, _cmd: Sel, notification: Id) {
    // SAFETY: AppKit passes a live `NSNotification`.
    let window = unsafe { notified_window(notification) };
    // The *monitor* in an effective `Borderless { monitor }` changed even when
    // the scale did not, and that is part of the configuration.
    record(delegate, RawEvent::BackingChanged { window });
}

/// `windowDidBecomeKey:`.
///
/// # Safety
///
/// Called only by AppKit, with a delegate this module created.
unsafe extern "C" fn window_did_become_key(delegate: Id, _cmd: Sel, notification: Id) {
    // SAFETY: AppKit passes a live `NSNotification`.
    let window = unsafe { notified_window(notification) };
    record(
        delegate,
        RawEvent::Focus {
            window,
            focused: true,
        },
    );
}

/// `windowDidResignKey:`.
///
/// # Safety
///
/// Called only by AppKit, with a delegate this module created.
unsafe extern "C" fn window_did_resign_key(delegate: Id, _cmd: Sel, notification: Id) {
    // SAFETY: AppKit passes a live `NSNotification`.
    let window = unsafe { notified_window(notification) };
    record(
        delegate,
        RawEvent::Focus {
            window,
            focused: false,
        },
    );
}

/// `windowWillClose:` — the window is going away without this shell asking.
///
/// # Safety
///
/// Called only by AppKit, with a delegate this module created.
unsafe extern "C" fn window_will_close(delegate: Id, _cmd: Sel, notification: Id) {
    // SAFETY: AppKit passes a live `NSNotification`.
    let window = unsafe { notified_window(notification) };
    record(delegate, RawEvent::Closed { window });
}

/// The screen-parameters observer. Named for this crate so it can never collide
/// with a real AppKit selector.
///
/// # Safety
///
/// Called only by `NSNotificationCenter`, with a delegate this module created.
unsafe extern "C" fn screens_changed(delegate: Id, _cmd: Sel, _notification: Id) {
    record(delegate, RawEvent::ScreensChanged);
}

/// The name of the class this module builds at runtime.
///
/// Not a per-process-unique name on purpose, exactly as the Win32 backend's
/// window class is not: two copies of this engine in one process should share
/// one class, and the [`OnceLock`] below is what makes that safe.
const DELEGATE_CLASS: &CStr = c"CrcblWindowDelegate";

/// The registration, once per process. `Err` carries what went wrong.
static DELEGATE: OnceLock<Result<usize, String>> = OnceLock::new();

/// Builds — or returns — the delegate class.
///
/// # Why it is built at runtime rather than declared
///
/// There is no Objective-C compiler in this build. `objc_allocateClassPair` plus
/// `class_addMethod` is what `@implementation` compiles *to*, and writing it out
/// is the whole of the "hand-written Objective-C runtime FFI" that
/// the windowing rules (`docs/backends.md`) ask for on this platform. The Win32 backend does
/// the same thing with `RegisterClassExW` and a `WNDPROC`; the difference is
/// only that Win32 has one entry point and this has one per message.
///
/// `objc_allocateClassPair` answering null means a class of that name already
/// exists — the same code loaded twice, in two modules — so the existing one is
/// looked up and used. It is ours by name and by method table, so delegating to
/// it is correct.
fn delegate_class() -> Result<Class, ShellError> {
    let outcome = DELEGATE.get_or_init(|| {
        let Some(superclass) = ffi::class(c"NSObject") else {
            return Err(
                "the Objective-C runtime has no NSObject, so this image has no \
                        Foundation in it"
                    .to_string(),
            );
        };
        // SAFETY: `NSObject` is a live class, the name is a NUL-terminated
        // literal, and no extra instance storage is asked for — the
        // delegate-to-shell mapping is a Rust table, see `DELEGATES`.
        let class = unsafe { ffi::objc_allocateClassPair(superclass, DELEGATE_CLASS.as_ptr(), 0) };
        if class.is_null() {
            // Already registered by another copy of this code in this process.
            let Some(existing) = ffi::class(DELEGATE_CLASS) else {
                return Err(
                    "objc_allocateClassPair refused CrcblWindowDelegate and no class \
                            of that name exists"
                        .to_string(),
                );
            };
            crcbl_core::log::debug!(
                "the {DELEGATE_CLASS:?} class was already registered in this process"
            );
            return Ok(existing as usize);
        }

        let void_notification = c"v@:@";
        let bool_notification = std::ffi::CString::new(format!("{}@:@", ffi::ENC_BOOL))
            .expect("the encoding characters contain no NUL");
        // Every entry is `(selector, implementation, type encoding)`, and the
        // encoding has to match the implementation: the runtime reads it to
        // build an `NSInvocation` if AppKit ever forwards one of these, and a
        // wrong return width there is a wrong-sized read nothing here would see.
        let methods: [(&CStr, Imp, &CStr); 8] = [
            (
                c"windowShouldClose:",
                // SAFETY: casting a correctly-typed `extern "C"` function to the
                // runtime's opaque `IMP`, which is how every method is
                // installed; the encoding beside it describes the real
                // signature.
                unsafe {
                    core::mem::transmute::<unsafe extern "C" fn(Id, Sel, Id) -> ObjcBool, Imp>(
                        window_should_close,
                    )
                },
                bool_notification.as_c_str(),
            ),
            (
                c"windowDidResize:",
                // SAFETY: as above.
                unsafe {
                    core::mem::transmute::<unsafe extern "C" fn(Id, Sel, Id), Imp>(
                        window_did_resize,
                    )
                },
                void_notification,
            ),
            (
                c"windowDidChangeBackingProperties:",
                // SAFETY: as above.
                unsafe {
                    core::mem::transmute::<unsafe extern "C" fn(Id, Sel, Id), Imp>(
                        window_did_change_backing,
                    )
                },
                void_notification,
            ),
            (
                c"windowDidChangeScreen:",
                // SAFETY: as above.
                unsafe {
                    core::mem::transmute::<unsafe extern "C" fn(Id, Sel, Id), Imp>(
                        window_did_change_screen,
                    )
                },
                void_notification,
            ),
            (
                c"windowDidBecomeKey:",
                // SAFETY: as above.
                unsafe {
                    core::mem::transmute::<unsafe extern "C" fn(Id, Sel, Id), Imp>(
                        window_did_become_key,
                    )
                },
                void_notification,
            ),
            (
                c"windowDidResignKey:",
                // SAFETY: as above.
                unsafe {
                    core::mem::transmute::<unsafe extern "C" fn(Id, Sel, Id), Imp>(
                        window_did_resign_key,
                    )
                },
                void_notification,
            ),
            (
                c"windowWillClose:",
                // SAFETY: as above.
                unsafe {
                    core::mem::transmute::<unsafe extern "C" fn(Id, Sel, Id), Imp>(
                        window_will_close,
                    )
                },
                void_notification,
            ),
            (
                SCREENS_CHANGED,
                // SAFETY: as above.
                unsafe {
                    core::mem::transmute::<unsafe extern "C" fn(Id, Sel, Id), Imp>(screens_changed)
                },
                void_notification,
            ),
        ];
        for (name, imp, types) in methods {
            // SAFETY: `class` is the class pair this call is building and has
            // not been registered yet, which is when methods may be added; the
            // implementation matches the encoding beside it.
            let added = unsafe { ffi::class_addMethod(class, ffi::sel(name), imp, types.as_ptr()) };
            if added == ffi::NO {
                return Err(format!(
                    "class_addMethod refused {name:?} on CrcblWindowDelegate"
                ));
            }
        }

        // Declaring conformance is not what makes the methods reachable — AppKit
        // dispatches them through `respondsToSelector:` — but `setDelegate:` on
        // a modern AppKit is typed against the protocol, and a delegate that
        // does not claim it is the kind of thing a future release starts
        // refusing. Cheap, and the absence would be silent.
        // SAFETY: the protocol may legitimately be absent (it is a linker-level
        // object), which `class_addProtocol` reports rather than crashing on.
        let protocol = unsafe { ffi::objc_getProtocol(c"NSWindowDelegate".as_ptr()) };
        if !protocol.is_null() {
            // SAFETY: `class` is still unregistered and `protocol` is live.
            unsafe { ffi::class_addProtocol(class, protocol) };
        }

        // SAFETY: `class` is a complete class pair that has not been registered.
        unsafe { ffi::objc_registerClassPair(class) };
        Ok(class as usize)
    });
    match outcome {
        Ok(class) => Ok(*class as Class),
        Err(detail) => Err(ShellError::Connect {
            backend: ShellBackend::AppKit,
            detail: detail.clone(),
        }),
    }
}

/// The selector the screen-parameters observer is registered under.
const SCREENS_CHANGED: &CStr = c"crcblScreenParametersChanged:";

/// One shell's delegate object, and its observer registration.
///
/// Owns an Objective-C object, so it has a [`Drop`] that releases it — there is
/// no ARC here and nothing else will.
#[derive(Debug)]
pub(in super::super) struct Delegate {
    object: Id,
}

impl Delegate {
    /// Creates the delegate and points it at `shared`.
    ///
    /// # Errors
    ///
    /// [`ShellError::Connect`] if the class could not be built or the object
    /// could not be allocated.
    pub(in super::super) fn new(shared: *const Shared) -> Result<Self, ShellError> {
        let class = delegate_class()?;
        // SAFETY: `class` is a registered class; `alloc` then `init` is the
        // designated way to create an `NSObject`, and the result is owned by
        // this struct with a retain count of one.
        let object = unsafe {
            let allocated = ffi::msg(class, ffi::sel(c"alloc"));
            ffi::msg(allocated, ffi::sel(c"init"))
        };
        if object.is_null() {
            return Err(ShellError::Connect {
                backend: ShellBackend::AppKit,
                detail: "[[CrcblWindowDelegate alloc] init] returned nil".to_string(),
            });
        }
        DELEGATES.with_borrow_mut(|table| table.push((object as usize, shared)));

        // The screen-parameters observer. `object:nil` means "from any sender",
        // which is right — the notification comes from `NSApplication`.
        // SAFETY: `defaultCenter` is a class method on a live class; the
        // observer, the selector and the name are all live, and `nil` is a legal
        // sender filter. The centre keeps an **unretained** reference to the
        // observer, which is why `drop` below removes it before releasing.
        unsafe {
            if let Some(centre_class) = ffi::class(c"NSNotificationCenter") {
                let centre = ffi::msg(centre_class, ffi::sel(c"defaultCenter"));
                let add: unsafe extern "C" fn(Id, Sel, Id, Sel, Id, Id) = ffi::msg_send();
                add(
                    centre,
                    ffi::sel(c"addObserver:selector:name:object:"),
                    object,
                    ffi::sel(SCREENS_CHANGED),
                    ffi::NSApplicationDidChangeScreenParametersNotification,
                    ptr::null_mut(),
                );
            }
        }
        Ok(Self { object })
    }

    /// The object to hand `setDelegate:`.
    pub(in super::super) const fn object(&self) -> Id {
        self.object
    }
}

impl Drop for Delegate {
    /// Deregisters the observer, forgets the shell mapping, and releases the
    /// object — in that order, and the order is the soundness argument.
    ///
    /// `NSNotificationCenter` holds an **unretained** reference to an observer,
    /// so an observer released while still registered leaves the centre with a
    /// dangling pointer it will message on the next display change. And a
    /// delegate whose mapping is still in [`DELEGATES`] could be handed a
    /// [`Shared`] the shell is about to drop; removing it first is what makes
    /// the raw pointer in that table sound.
    fn drop(&mut self) {
        // SAFETY: `self.object` is the live object this struct allocated.
        unsafe {
            if let Some(centre_class) = ffi::class(c"NSNotificationCenter") {
                let centre = ffi::msg(centre_class, ffi::sel(c"defaultCenter"));
                ffi::msg1_void(centre, ffi::sel(c"removeObserver:"), self.object);
            }
        }
        DELEGATES
            .with_borrow_mut(|table| table.retain(|(known, _)| *known != self.object as usize));
        // SAFETY: one `release` for the one retain `alloc` gave it. Nothing else
        // holds a reference: the windows' `delegate` slot is weak, and it has
        // been cleared by `AppKitShell::drop` before this runs.
        unsafe { ffi::msg_void(self.object, ffi::sel(c"release")) };
    }
}
