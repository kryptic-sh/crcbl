//! The `NSWindow` and `NSPanel` subclasses this backend registers at runtime.

use core::ffi::CStr;
use std::sync::OnceLock;

use crate::{
    ShellBackend,
    ShellError,
};

use super::super::ffi::{
    self,
    Class,
    Id,
    Imp,
    NSRect,
    ObjcBool,
    Sel,
    YES,
};

/// The name of the `NSWindow` subclass this module builds at runtime.
const WINDOW_CLASS: &CStr = c"CrcblWindow";

/// The registration, once per process. `Err` carries what went wrong.
static WINDOW: OnceLock<Result<usize, String>> = OnceLock::new();
/// The same, for [`panel_class`]'s keyboard-taking panel.
static PANEL: OnceLock<Result<usize, String>> = OnceLock::new();
/// The same, for [`panel_class`]'s panel that never takes the keyboard.
static PASSIVE_PANEL: OnceLock<Result<usize, String>> = OnceLock::new();

/// `canBecomeKeyWindow` / `canBecomeMainWindow` — **always `YES`**.
///
/// One implementation for both, because the answer and the signature are the
/// same and two copies would be two things to keep in step. See the
/// [module docs](super) for what returning `NO` costs a borderless window.
///
/// # Safety
///
/// Called only by AppKit, on an instance of the class built below.
unsafe extern "C" fn can_become(_window: Id, _cmd: Sel) -> ObjcBool {
    YES
}

/// `canBecomeKeyWindow` / `canBecomeMainWindow` — **always `NO`**: a panel
/// that takes no keyboard, and the main-window question for every panel.
///
/// # Safety
///
/// Called only by AppKit, on an instance of a class built below.
unsafe extern "C" fn cannot_become(_window: Id, _cmd: Sel) -> ObjcBool {
    ffi::NO
}

/// `constrainFrameRect:toScreen:` — **the rectangle it was handed, unchanged**.
///
/// See the [module docs](super) for the argument. In short: every frame this
/// backend sets comes from an `NSScreen` rectangle, and AppKit's default
/// implementation silently moves such a frame to keep a title bar below the menu
/// bar — preserving the size and changing the origin, which is a borderless
/// window of exactly the right extent hanging off two edges of the display.
///
/// `screen` is ignored rather than consulted: the caller has already chosen the
/// screen, and this method exists to stop a second opinion being applied to that
/// choice.
///
/// # Safety
///
/// Called only by AppKit, on an instance of the class built below.
unsafe extern "C" fn constrain_frame(_window: Id, _cmd: Sel, frame: NSRect, _screen: Id) -> NSRect {
    frame
}

/// Builds — or returns — the `NSWindow` subclass.
///
/// Same shape and same reasoning as [`app`](super::super::app)'s delegate class,
/// including the already-registered fallback: a null from
/// `objc_allocateClassPair` means the same code is loaded twice in one process,
/// and the class that is already there is ours by name and by method table.
pub(super) fn window_class() -> Result<Class, ShellError> {
    build_class(&ClassSpec {
        superclass: c"NSWindow",
        name: WINDOW_CLASS,
        key: can_become,
        main: can_become,
        cell: &WINDOW,
    })
}

/// The `NSPanel` subclass a [panel](crate::WindowRole::Panel) is made of:
/// one that can take the keyboard, and one that never does, which is what
/// keeps a click on a bar from taking the keyboard from the window the user
/// is typing in. Neither becomes the main window, which a panel never is.
pub(in super::super) fn panel_class(takes_keyboard: bool) -> Result<Class, ShellError> {
    if takes_keyboard {
        build_class(&ClassSpec {
            superclass: c"NSPanel",
            name: c"CrcblPanel",
            key: can_become,
            main: cannot_become,
            cell: &PANEL,
        })
    } else {
        build_class(&ClassSpec {
            superclass: c"NSPanel",
            name: c"CrcblPassivePanel",
            key: cannot_become,
            main: cannot_become,
            cell: &PASSIVE_PANEL,
        })
    }
}

/// What [`build_class`] registers: the superclass, the name, the answers to
/// `canBecomeKeyWindow` and `canBecomeMainWindow`, and the once-per-process
/// cell the registration is kept in.
struct ClassSpec {
    superclass: &'static CStr,
    name: &'static CStr,
    key: unsafe extern "C" fn(Id, Sel) -> ObjcBool,
    main: unsafe extern "C" fn(Id, Sel) -> ObjcBool,
    cell: &'static OnceLock<Result<usize, String>>,
}

/// Builds — or returns — one of this module's runtime subclasses; see
/// [`window_class`].
fn build_class(spec: &ClassSpec) -> Result<Class, ShellError> {
    let outcome = spec.cell.get_or_init(|| {
        let Some(superclass) = ffi::class(spec.superclass) else {
            return Err(format!(
                "the Objective-C runtime has no {:?}, so this image has no AppKit in it",
                spec.superclass
            ));
        };
        // SAFETY: `NSWindow` is a live class, the name is a NUL-terminated
        // literal, and no extra instance storage is asked for.
        let class = unsafe { ffi::objc_allocateClassPair(superclass, spec.name.as_ptr(), 0) };
        if class.is_null() {
            let Some(existing) = ffi::class(spec.name) else {
                return Err(format!(
                    "objc_allocateClassPair refused {:?} and no class of that name exists",
                    spec.name
                ));
            };
            crcbl_core::log::debug!(
                "the {:?} class was already registered in this process",
                spec.name
            );
            return Ok(existing as usize);
        }

        let predicate = std::ffi::CString::new(format!("{}@:", ffi::ENC_BOOL))
            .expect("the encoding characters contain no NUL");
        for (name, answer) in [
            (c"canBecomeKeyWindow", spec.key),
            (c"canBecomeMainWindow", spec.main),
        ] {
            // SAFETY: casting a correctly-typed `extern "C"` function to the
            // runtime's opaque `IMP`; the encoding beside it describes the real
            // signature, and the class pair is not yet registered.
            let imp = unsafe {
                core::mem::transmute::<unsafe extern "C" fn(Id, Sel) -> ObjcBool, Imp>(answer)
            };
            // SAFETY: as above.
            if unsafe { ffi::class_addMethod(class, ffi::sel(name), imp, predicate.as_ptr()) }
                == ffi::NO
            {
                return Err(format!(
                    "class_addMethod refused {name:?} on {:?}",
                    spec.name
                ));
            }
        }

        // `NSRect constrainFrameRect:(NSRect)frame toScreen:(NSScreen *)screen`
        // — a rectangle returned, a rectangle and an object taken. See the
        // module docs of `super` for why this backend answers it unchanged.
        let constrain = std::ffi::CString::new(format!("{rect}@:{rect}@", rect = ffi::ENC_RECT))
            .expect("the encoding characters contain no NUL");
        // SAFETY: as above. The `NSRect` return is what makes this a separate
        // registration from the two predicates rather than another turn of that
        // loop: it needs its own signature and its own type encoding, and the
        // compiler emits whichever struct-return convention the target uses.
        let imp = unsafe {
            core::mem::transmute::<unsafe extern "C" fn(Id, Sel, NSRect, Id) -> NSRect, Imp>(
                constrain_frame,
            )
        };
        // SAFETY: as above.
        if unsafe {
            ffi::class_addMethod(
                class,
                ffi::sel(c"constrainFrameRect:toScreen:"),
                imp,
                constrain.as_ptr(),
            )
        } == ffi::NO
        {
            return Err(format!(
                "class_addMethod refused constrainFrameRect:toScreen: on {:?}",
                spec.name
            ));
        }
        // SAFETY: a complete class pair that has not been registered.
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

/// That `CrcblWindow` really carries the three overrides it is built for.
///
/// The same shape and the same argument as [`view`](super::super::view)'s class suite:
/// `objc_allocateClassPair` and `class_addMethod` are Objective-C **runtime**
/// calls, thread-safe and needing no `NSApplication`, so a spawned `#[test]`
/// body may build this class and ask what it implements — see
/// [`session_support`](crate::appkit::session_support) for the rule and for what
/// it costs to get it wrong.
///
/// What it catches is a method the runtime **refused** and a selector spelled
/// wrong, both of which leave the superclass's implementation in place and fail
/// silently: a `canBecomeKeyWindow` that never runs is a borderless window that
/// stops taking keystrokes, and a `constrainFrameRect:toScreen:` that never runs
/// is a borderless window at the wrong origin — which is a defect that shipped
/// and that only `tests/appkit_session.rs`'s AppKit readback found.
#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    #[test]
    fn the_window_class_installs_every_override_a_borderless_window_needs() {
        let class = window_class().expect("CrcblWindow is built from runtime calls alone");

        for selector in [
            // Without these two a borderless window cannot take the keyboard or
            // the menu bar, because `NSWindowStyleMaskBorderless` is zero.
            c"canBecomeKeyWindow",
            c"canBecomeMainWindow",
            // And without this one AppKit is entitled to move any frame this
            // backend sets, keeping the size and changing the origin.
            c"constrainFrameRect:toScreen:",
        ] {
            // SAFETY: a class is an object, and every object answers
            // `instancesRespondToSelector:`.
            let installed = unsafe {
                let send: unsafe extern "C" fn(Id, Sel, Sel) -> ObjcBool = ffi::msg_send();
                send(
                    class,
                    ffi::sel(c"instancesRespondToSelector:"),
                    ffi::sel(selector),
                ) != ffi::NO
            };
            assert!(installed, "CrcblWindow does not implement {selector:?}");
        }
    }
}
