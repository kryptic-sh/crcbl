//! Objective-C runtime FFI and main-thread guard tests for [`AppKitShell`].

use core::ffi::CStr;

use super::super::ffi::{
    Imp,
    NSPoint,
    NSRect,
    NSSize,
    ObjcBool,
    Sel,
};
use super::*;

/// A rectangle no ABI would produce by accident, so a struct return that
/// went through the wrong trampoline is visibly wrong rather than
/// plausibly zero.
const PROBE_RECT: NSRect = NSRect::new(-12.5, 37.25, 1280.75, 720.125);

/// `(id, SEL) -> NSRect` — the shape that needs `objc_msgSend_stret` on
/// x86_64 and must not use it on aarch64.
///
/// # Safety
///
/// Called only by the runtime, on an instance of the probe class.
unsafe extern "C" fn probe_rect(_this: Id, _cmd: Sel) -> NSRect {
    PROBE_RECT
}

/// `(id, SEL, NSRect) -> f64` — a large struct **argument**, which is the
/// other half of the same ABI question.
///
/// # Safety
///
/// Called only by the runtime, on an instance of the probe class.
unsafe extern "C" fn probe_area(_this: Id, _cmd: Sel, rect: NSRect) -> f64 {
    rect.size.width * rect.size.height
}

/// `(id, SEL) -> BOOL`.
///
/// # Safety
///
/// Called only by the runtime, on an instance of the probe class.
unsafe extern "C" fn probe_flag(_this: Id, _cmd: Sel) -> ObjcBool {
    ffi::YES
}

/// Builds the probe class once, exactly as `app::delegate::delegate_class` builds the
/// delegate: allocate, add methods with their encodings, register.
fn probe_class() -> Id {
    use std::sync::OnceLock;
    static PROBE: OnceLock<usize> = OnceLock::new();
    *PROBE.get_or_init(|| {
        let superclass = ffi::class(c"NSObject").expect("Foundation is linked");
        // SAFETY: a live superclass and a NUL-terminated literal name.
        let class =
            unsafe { ffi::objc_allocateClassPair(superclass, c"CrcblFfiProbe".as_ptr(), 0) };
        assert!(!class.is_null(), "objc_allocateClassPair refused the probe");
        let bool_encoding = std::ffi::CString::new(format!("{}@:", ffi::ENC_BOOL)).unwrap();
        let methods: [(&CStr, Imp, &CStr); 3] = [
            (
                c"crcblProbeRect",
                // SAFETY: a correctly-typed `extern "C"` function cast to
                // the runtime's opaque IMP, with the matching encoding.
                unsafe {
                    core::mem::transmute::<unsafe extern "C" fn(Id, Sel) -> NSRect, Imp>(probe_rect)
                },
                c"{CGRect={CGPoint=dd}{CGSize=dd}}@:",
            ),
            (
                c"crcblProbeArea:",
                // SAFETY: as above.
                unsafe {
                    core::mem::transmute::<unsafe extern "C" fn(Id, Sel, NSRect) -> f64, Imp>(
                        probe_area,
                    )
                },
                c"d@:{CGRect={CGPoint=dd}{CGSize=dd}}",
            ),
            (
                c"crcblProbeFlag",
                // SAFETY: as above.
                unsafe {
                    core::mem::transmute::<unsafe extern "C" fn(Id, Sel) -> ObjcBool, Imp>(
                        probe_flag,
                    )
                },
                bool_encoding.as_c_str(),
            ),
        ];
        for (name, imp, types) in methods {
            // SAFETY: the class pair is allocated and not yet registered.
            let added = unsafe { ffi::class_addMethod(class, ffi::sel(name), imp, types.as_ptr()) };
            assert_ne!(added, ffi::NO, "class_addMethod refused {name:?}");
        }
        // SAFETY: a complete, unregistered class pair.
        unsafe { ffi::objc_registerClassPair(class) };
        class as usize
    }) as Id
}

#[test]
fn every_message_signature_this_backend_transmutes_dispatches_correctly() {
    // The aarch64 hazard, checked end to end: `objc_msgSend` has no variadic
    // ABI there, so a wrong signature reads its arguments out of the wrong
    // registers — it compiles, it links, it runs, and it is wrong. Both
    // sides of these calls are ours, so a mismatch is visible as a value
    // rather than as a crash somewhere later.
    let _pool = AutoreleasePool::push();
    let class = probe_class();
    // SAFETY: a registered class; `alloc`/`init` is how an `NSObject` is
    // made, and the object is released at the end of this test.
    let probe = unsafe {
        let allocated = ffi::msg(class, ffi::sel(c"alloc"));
        ffi::msg(allocated, ffi::sel(c"init"))
    };
    assert!(!probe.is_null(), "[[CrcblFfiProbe alloc] init] was nil");

    // A 32-byte struct **return**. On x86_64 this must go through
    // `objc_msgSend_stret` and on aarch64 it must not; getting it wrong on
    // either produces garbage rather than `PROBE_RECT`.
    // SAFETY: the probe implements this selector with this signature.
    let returned = unsafe { ffi::msg_rect(probe, ffi::sel(c"crcblProbeRect")) };
    assert_eq!(
        returned, PROBE_RECT,
        "an NSRect returned through the wrong msgSend trampoline"
    );

    // A 32-byte struct **argument**, which never uses the stret trampoline.
    // SAFETY: the probe implements this selector with this signature.
    let area = unsafe {
        let send: unsafe extern "C" fn(Id, Sel, NSRect) -> f64 = ffi::msg_send();
        send(probe, ffi::sel(c"crcblProbeArea:"), PROBE_RECT)
    };
    assert!(
        (area - PROBE_RECT.size.width * PROBE_RECT.size.height).abs() < 1e-9,
        "an NSRect argument arrived as something else: {area}"
    );

    // `BOOL`, which is `signed char` on one architecture and `_Bool` on the
    // other — the reason `ObjcBool` is `i8` and never Rust's `bool`.
    // SAFETY: the probe implements this selector with this signature.
    assert!(unsafe { ffi::msg_bool(probe, ffi::sel(c"crcblProbeFlag")) });

    // And the runtime's own answer about what it installed.
    // SAFETY: every object answers `respondsToSelector:`.
    unsafe {
        assert!(ffi::responds_to(probe, ffi::sel(c"crcblProbeRect")));
        assert!(!ffi::responds_to(probe, ffi::sel(c"crcblNoSuchMethod")));
        ffi::msg_void(probe, ffi::sel(c"release"));
    }
}

#[test]
fn foundation_round_trips_through_the_named_message_wrappers() {
    // The other shapes, against classes whose behaviour is defined by
    // somebody else — so this checks the wrappers rather than checking a
    // probe against itself.
    let _pool = AutoreleasePool::push();

    // `msg_send` with a `*const c_char` argument, `msg` with no argument and
    // a pointer return, and the string helpers over both.
    // SAFETY: an autoreleased string, valid for the pool above.
    let string = unsafe { ffi::nsstring("59.94 Hz — ✓") }.expect("no interior NUL");
    // SAFETY: a live NSString.
    assert_eq!(
        unsafe { ffi::string_from_nsstring(string) }.as_deref(),
        Some("59.94 Hz — ✓"),
        "UTF-8 did not survive the round trip"
    );
    // SAFETY: a live NSString; a string with an interior NUL is refused
    // before any message is sent.
    assert!(unsafe { ffi::nsstring("bad\0title") }.is_none());

    // `msg_usize`: a count, in UTF-16 code units, which is what `length`
    // means and is not the byte length.
    // SAFETY: a live NSString.
    let length = unsafe { ffi::msg_usize(string, ffi::sel(c"length")) };
    assert_eq!(length, "59.94 Hz — ✓".encode_utf16().count());

    // `msg_f64`: a `CGFloat`/`double` return.
    // SAFETY: a live NSString; `doubleValue` parses its leading number.
    let parsed = unsafe { ffi::msg_f64(string, ffi::sel(c"doubleValue")) };
    assert!((parsed - 59.94).abs() < 1e-9, "doubleValue gave {parsed}");

    // A 16-byte struct return, which goes back in registers on both ABIs and
    // therefore must **not** use the stret trampoline — `msg_send` rather
    // than `msg_send_stret`, and the signature spelled out here because no
    // named wrapper has a second caller to earn one.
    let value_class = ffi::class(c"NSValue").expect("Foundation is linked");
    // SAFETY: `valueWithSize:` takes an `NSSize` and returns an
    // autoreleased `NSValue`; `sizeValue` reads it back.
    let (boxed, unboxed) = unsafe {
        let with_size: unsafe extern "C" fn(Id, Sel, NSSize) -> Id = ffi::msg_send();
        let boxed = with_size(
            value_class,
            ffi::sel(c"valueWithSize:"),
            NSSize::new(1280.0, 720.5),
        );
        let size_value: unsafe extern "C" fn(Id, Sel) -> NSSize = ffi::msg_send();
        (boxed, size_value(boxed, ffi::sel(c"sizeValue")))
    };
    assert!(!boxed.is_null());
    assert_eq!(unboxed, NSSize::new(1280.0, 720.5));

    // And `msg_rect` against Foundation rather than against our own probe,
    // so both halves of the stret decision are checked against code we did
    // not write.
    // SAFETY: `valueWithRect:` takes an `NSRect` and returns an
    // autoreleased `NSValue`; `rectValue` reads it back.
    let round_tripped = unsafe {
        let with_rect: unsafe extern "C" fn(Id, Sel, NSRect) -> Id = ffi::msg_send();
        let boxed = with_rect(value_class, ffi::sel(c"valueWithRect:"), PROBE_RECT);
        ffi::msg_rect(boxed, ffi::sel(c"rectValue"))
    };
    assert_eq!(round_tripped, PROBE_RECT);
    assert_eq!(round_tripped.origin, NSPoint { x: -12.5, y: 37.25 });
}

#[test]
fn a_class_this_image_does_not_have_is_none_rather_than_nil() {
    // The difference between a diagnosis and a shell that sends messages to
    // `nil` forever, doing nothing and reporting zero.
    assert!(ffi::class(c"NSObject").is_some());
    assert!(ffi::class(c"NSApplication").is_some(), "AppKit is linked");
    assert!(
        ffi::class(c"CAMetalLayer").is_some(),
        "QuartzCore is linked"
    );
    assert!(ffi::class(c"NoSuchClassAnywhere").is_none());

    // Selectors always exist, because registering one is what asking for it
    // does — which is why `sel` has no `Option` and `class` does.
    assert!(!ffi::sel(c"description").is_null());
    assert_eq!(ffi::sel(c"description"), ffi::sel(c"description"));
    assert_ne!(ffi::sel(c"description"), ffi::sel(c"hash"));
}

#[test]
fn opening_the_shell_off_the_main_thread_is_refused_by_name() {
    // The guard, exercised the way it will really be hit. AppKit raises an
    // Objective-C exception from `nextEventMatchingMask:` on a secondary
    // thread and an exception unwinding into Rust is undefined behaviour, so
    // "fails loudly" has to mean *before* the first AppKit call, not during
    // it.
    //
    // A thread is spawned explicitly rather than relying on the test body
    // already being on one: libtest's threading is not part of this
    // backend's contract, and a harness that ever ran bodies on the main
    // thread would silently turn this into a test of nothing.
    let outcome = std::thread::spawn(|| match AppKitShell::open() {
        Ok(_) => Err("a shell was opened on a spawned thread".to_string()),
        Err(error) => Ok(error.to_string()),
    })
    .join()
    .expect("the probe thread panicked");
    let message = outcome.expect("open() must refuse off the main thread");
    assert!(
        message.contains("main thread"),
        "the refusal has to name the rule, or nobody can act on it: {message}"
    );
}

#[test]
fn the_runner_has_a_graphics_session_at_all() {
    // CoreGraphics rather than AppKit, deliberately: these calls are
    // documented thread-safe, so this is the one thing about the runner's
    // display that a spawned test body can ask. `0` is what a process with
    // no window server gets, and it is what a future window-session pass
    // would fail on first.
    let display = monitors::main_display();
    assert_ne!(
        display, 0,
        "CGMainDisplayID answered 0, so this runner has no graphics session and no \
         AppKit window could open on it either"
    );
    // Not asserted to be non-zero: CoreGraphics genuinely declines to state
    // a rate for some displays, and `MonitorInfo::refresh_millihertz`
    // documents zero as "cannot determine". Printed so that the first run
    // says which kind of display this is.
    let millihertz = monitors::refresh_millihertz(display);
    println!("main display {display}: {millihertz} mHz");
    assert!(millihertz == 0 || millihertz > 20_000, "{millihertz} mHz");
}
