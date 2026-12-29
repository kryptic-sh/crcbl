//! `NSTextInputClient` callbacks, marked-text tracking, and input-context
//! helpers for `CrcblView`.

use core::ptr;

use super::super::app;
use super::super::events::RawEvent;
use super::super::ffi::{
    self,
    Class,
    Id,
    NSPoint,
    NSRange,
    NSRect,
    NSUInteger,
    ObjcBool,
    Sel,
    YES,
};
use super::super::geometry;
use super::super::keys;
use super::{
    delegate_of,
    window_of,
};

/// An `NSString`'s contents, whether it arrived as one or inside an
/// `NSAttributedString`.
///
/// `insertText:` and `setMarkedText:` are both documented to hand over either,
/// and an input method really does use both — the attributed form carries the
/// underlining a pre-edit is drawn with.
///
/// # Safety
///
/// `string` must be a live `NSString` or `NSAttributedString`, or `nil`, with an
/// autorelease pool in scope.
unsafe fn plain_string(string: Id) -> Option<String> {
    if string.is_null() {
        return None;
    }
    let plain = match ffi::class(c"NSAttributedString") {
        // SAFETY: `isKindOfClass:` is on `NSObject` and takes a live class.
        Some(attributed) if unsafe { is_kind_of(string, attributed) } => {
            // SAFETY: `-[NSAttributedString string]` returns the backing
            // `NSString`, autoreleased into the caller's pool.
            unsafe { ffi::msg(string, ffi::sel(c"string")) }
        }
        _ => string,
    };
    // SAFETY: a live `NSString`, with a pool in scope.
    unsafe { ffi::string_from_nsstring(plain) }
}

/// `-[NSObject isKindOfClass:]`.
///
/// # Safety
///
/// `object` must be a live object and `class` a live class.
unsafe fn is_kind_of(object: Id, class: Class) -> bool {
    // SAFETY: on `NSObject`, so every object implements it with this signature.
    let send: unsafe extern "C" fn(Id, Sel, Class) -> ObjcBool = unsafe { ffi::msg_send() };
    unsafe { send(object, ffi::sel(c"isKindOfClass:"), class) != ffi::NO }
}

/// `insertText:replacementRange:` — **the only place text exists.**
///
/// Called by the input method, from inside `interpretKeyEvents:`. A commit
/// while text is marked replaces it, so the pre-edit ends first. The string is
/// filtered for control characters, because the input method really does commit
/// `\r` for Return and `\t` for Tab, and
/// [`TextCommit`](crate::ShellEvent::TextCommit) means *text* — the same filter
/// the other three backends apply. A commit that is entirely control characters
/// produces no event at all, which is what keeps
/// [`TextCommit::text`](crate::ShellEvent::TextCommit) non-empty.
///
/// # Safety
///
/// Called only by the input method, on an instance of the class built by `super::view_class`.
pub(super) unsafe extern "C" fn insert_text(
    view: Id,
    _cmd: Sel,
    string: Id,
    _replacement: NSRange,
) {
    // A commit replaces whatever was marked, so the pre-edit ends here, ahead
    // of the commit — and only if there was one, so plain typing, which
    // commits with nothing marked, records nothing extra per keystroke.
    // SAFETY: a live view.
    if unsafe { end_marked(view) } {
        // SAFETY: a live view.
        unsafe { record_preedit(view, String::new(), None) };
    }
    // SAFETY: the input method passes an `NSString` or an `NSAttributedString`,
    // and the pool `pump` holds is in scope.
    let Some(text) = (unsafe { plain_string(string) }) else {
        return;
    };
    let text: String = text.chars().filter(|c| keys::is_text(*c)).collect();
    if text.is_empty() {
        return;
    }
    // SAFETY: a live view.
    let window = unsafe { window_of(view) };
    if window.is_null() {
        return;
    }
    // SAFETY: as above.
    let delegate = unsafe { delegate_of(view) };
    let stamp = app::with_shared(delegate, |shared| {
        shared.push_text(window as usize, text);
        // The keystroke's own timestamp, stashed by `keyDown:` before it handed
        // the event over — not the moment the input method got round to it.
        shared.keying()
    });
    let Some(seconds) = stamp else { return };
    app::record(
        delegate,
        RawEvent::TextCommitted {
            window: window as usize,
            seconds,
        },
    );
}

/// `doCommandBySelector:` — **deliberately nothing.**
///
/// The default implementation beeps at any command it does not recognize, and
/// `interpretKeyEvents:` turns Escape, Tab, Return and every arrow key into one.
/// A game would beep once per keystroke. The key edges themselves are already
/// reported from `keyDown:`, so nothing is lost by refusing to act here.
///
/// # Safety
///
/// Called only by the input method, on an instance of the class built by `super::view_class`.
pub(super) unsafe extern "C" fn do_command_by_selector(_view: Id, _cmd: Sel, _selector: Sel) {}

/// `setMarkedText:selectedRange:replacementRange:` — the pre-edit string.
///
/// Its length is always recorded, because an input method cannot compose at
/// all without something answering `hasMarkedText` and `markedRange`
/// consistently — and that includes a dead key, whose accent is marked text
/// until the next key. It is *reported* as a
/// [`TextPreedit`](crate::ShellEvent::TextPreedit) only for a window whose
/// field composes; see [`record_preedit`] and the [module docs](super). An
/// empty string is the composition deleted back to nothing, which ends the
/// pre-edit. The selection is the input method's cursor, in UTF-16 units of
/// this string, and [`keys::marked_preedit`] converts it.
///
/// # Safety
///
/// Called only by the input method, on an instance of the class built by `super::view_class`.
pub(super) unsafe extern "C" fn set_marked_text(
    view: Id,
    _cmd: Sel,
    string: Id,
    selected: NSRange,
    _replacement: NSRange,
) {
    // SAFETY: the input method passes an `NSString` or `NSAttributedString`.
    let text = unsafe { plain_string(string) }.unwrap_or_default();
    let units = text.encode_utf16().count();
    // SAFETY: a live view.
    let window = unsafe { window_of(view) } as usize;
    // SAFETY: as above.
    unsafe { app::with_shared(delegate_of(view), |s| s.set_marked(window, units)) };
    let (text, cursor) = keys::marked_preedit(&text, selected);
    // SAFETY: a live view.
    unsafe { record_preedit(view, text, cursor) };
}

/// `unmarkText` — the composition is over: committed as it stands, or given
/// up on. Either way the pre-edit ends.
///
/// # Safety
///
/// Called only by the input method, on an instance of the class built by `super::view_class`.
pub(super) unsafe extern "C" fn unmark_text(view: Id, _cmd: Sel) {
    // SAFETY: a live view.
    if unsafe { end_marked(view) } {
        // SAFETY: a live view.
        unsafe { record_preedit(view, String::new(), None) };
    }
}

/// Forgets the marked text this view's window held, answering whether it held
/// any — which is whether a pre-edit may have been reported that now has to
/// end.
///
/// # Safety
///
/// `view` must be a live `NSView`.
unsafe fn end_marked(view: Id) -> bool {
    // SAFETY: a live view.
    let window = unsafe { window_of(view) } as usize;
    // SAFETY: as above.
    let was = unsafe { app::with_shared(delegate_of(view), |s| s.take_marked(window)) };
    was.unwrap_or(0) > 0
}

/// How much text this view's window holds marked.
///
/// # Safety
///
/// `view` must be a live `NSView`.
unsafe fn marked_of(view: Id) -> usize {
    // SAFETY: a live view.
    let window = unsafe { window_of(view) } as usize;
    // SAFETY: as above.
    unsafe { app::with_shared(delegate_of(view), |s| s.marked(window)) }.unwrap_or(0)
}

/// Records a pre-edit against the shell that owns this view's window — if
/// that window's field composes.
///
/// The gate is read here, at the moment the input method speaks, rather than
/// when the pump translates: a window with no field, or a sensitive one, still
/// composes dead keys through marked text, and what it composes is never
/// queued. The payload goes on [`Shared`](super::super::app::Shared) **before** the
/// marker, for the reason [`perform_drag_operation`](super::drag::perform_drag_operation) gives. Ending a pre-edit
/// nobody was shown is filtered later, by the shell's
/// [`Composing`](crate::preedit::Composing), as on Win32.
///
/// # Safety
///
/// `view` must be a live `NSView`.
unsafe fn record_preedit(view: Id, text: String, cursor: Option<usize>) {
    // SAFETY: a live view.
    let window = unsafe { window_of(view) };
    if window.is_null() {
        return;
    }
    // SAFETY: as above.
    let delegate = unsafe { delegate_of(view) };
    let stamp = app::with_shared(delegate, |shared| {
        if !keys::field_composes(shared.field_of(window as usize)) {
            return None;
        }
        shared.push_preedit(window as usize, text, cursor);
        // The keystroke's own timestamp, as `insertText:` uses.
        Some(shared.keying())
    })
    .flatten();
    let Some(seconds) = stamp else { return };
    app::record(
        delegate,
        RawEvent::Preedit {
            window: window as usize,
            seconds,
        },
    );
}

/// `hasMarkedText`.
///
/// # Safety
///
/// Called only by the input method, on an instance of the class built by `super::view_class`.
pub(super) unsafe extern "C" fn has_marked_text(view: Id, _cmd: Sel) -> ObjcBool {
    // SAFETY: a live view.
    if unsafe { marked_of(view) } > 0 {
        YES
    } else {
        ffi::NO
    }
}

/// `markedRange`.
///
/// # Safety
///
/// Called only by the input method, on an instance of the class built by `super::view_class`.
pub(super) unsafe extern "C" fn marked_range(view: Id, _cmd: Sel) -> NSRange {
    // SAFETY: a live view.
    match unsafe { marked_of(view) } {
        0 => NSRange::NONE,
        units => NSRange::new(0, units),
    }
}

/// `selectedRange` — always empty.
///
/// This backend has no document to select in; the seam delivers committed text
/// and nothing else. `NSNotFound` is the documented way to say so, and a length
/// of zero at location zero would instead claim an empty selection at the start
/// of a document that does not exist.
///
/// # Safety
///
/// Called only by the input method, on an instance of the class built by `super::view_class`.
pub(super) unsafe extern "C" fn selected_range(_view: Id, _cmd: Sel) -> NSRange {
    NSRange::NONE
}

/// `attributedSubstringForProposedRange:actualRange:` — always `nil`.
///
/// There is no document to read back, and `nil` is what the protocol documents
/// for a client that cannot answer.
///
/// # Safety
///
/// Called only by the input method, on an instance of the class built by `super::view_class`.
pub(super) unsafe extern "C" fn attributed_substring(
    _view: Id,
    _cmd: Sel,
    _range: NSRange,
    _actual: *mut NSRange,
) -> Id {
    ptr::null_mut()
}

/// `validAttributesForMarkedText` — an empty array.
///
/// The attributes a client is willing to have applied to its pre-edit, and this
/// view applies none: the pre-edit goes to the app as
/// [`ShellEvent::TextPreedit`](crate::ShellEvent::TextPreedit), whose text
/// input draws it.
///
/// # Safety
///
/// Called only by the input method, on an instance of the class built by `super::view_class`.
pub(super) unsafe extern "C" fn valid_attributes(_view: Id, _cmd: Sel) -> Id {
    let Some(class) = ffi::class(c"NSArray") else {
        return ptr::null_mut();
    };
    // SAFETY: `+[NSArray array]` returns an autoreleased empty array, which is
    // valid for the pool `pump` holds.
    unsafe { ffi::msg(class, ffi::sel(c"array")) }
}

/// `firstRectForCharacterRange:actualRange:` — where the candidate window goes.
///
/// The area [`set_text_input_area`](crate::Shell::set_text_input_area) last
/// gave for this window, in AppKit screen coordinates: points, Y up from the
/// bottom-left of the primary display. [`geometry::text_area`] takes it from
/// the window's client pixels to the view's points, and the window converts
/// that to the screen — the view is the content view, at the window's origin,
/// which [`warp_pointer`](crate::Shell::warp_pointer) relies on too. Every
/// range is answered with the same rectangle, because the seam names a caret
/// and not a document to measure characters in; `actualRange` is left alone,
/// which the protocol allows.
///
/// With no area given — or one handed back with `None` — it is the window's
/// own origin, and the candidate list opens at the bottom-left of the window:
/// the one place this backend can name without a caret.
///
/// # Safety
///
/// Called only by the input method, on an instance of the class built by `super::view_class`.
pub(super) unsafe extern "C" fn first_rect(
    view: Id,
    _cmd: Sel,
    _range: NSRange,
    _actual: *mut NSRange,
) -> NSRect {
    // SAFETY: a live view.
    let window = unsafe { window_of(view) };
    if window.is_null() {
        return NSRect::default();
    }
    // SAFETY: as above.
    let area = unsafe { app::with_shared(delegate_of(view), |s| s.area_of(window as usize)) };
    let local = match area.flatten() {
        // SAFETY: `bounds` and `backingScaleFactor` are accessors of the live
        // view and its live window, answering an `NSRect` and a `CGFloat`.
        Some(area) => unsafe {
            let bounds = ffi::msg_rect(view, ffi::sel(c"bounds"));
            let scale = ffi::msg_f64(window, ffi::sel(c"backingScaleFactor"));
            geometry::text_area(area, bounds.size.height, scale)
        },
        None => NSRect::new(0.0, 0.0, 0.0, 0.0),
    };
    // SAFETY: `convertRectToScreen:` takes and returns an `NSRect`, which is 32
    // bytes and therefore the one shape that needs the struct-return
    // trampoline on x86_64.
    unsafe {
        let convert: unsafe extern "C" fn(Id, Sel, NSRect) -> NSRect = ffi::msg_send_stret();
        convert(window, ffi::sel(c"convertRectToScreen:"), local)
    }
}

/// `characterIndexForPoint:` — always zero.
///
/// Asked when the user clicks inside a pre-edit. There is no document to index
/// into, and zero is the only in-range answer.
///
/// # Safety
///
/// Called only by the input method, on an instance of the class built by `super::view_class`.
pub(super) unsafe extern "C" fn character_index_for_point(
    _view: Id,
    _cmd: Sel,
    _point: NSPoint,
) -> NSUInteger {
    0
}

/// The view's `NSTextInputContext`, or null.
///
/// Non-nil because the class conforms to `NSTextInputClient` — see
/// [`install`](super::install) — and kept by the view once made, so the restriction
/// [`allow_input_methods`] sets on it lasts as long as the view.
///
/// # Safety
///
/// `view` must be a live `NSView`, on the main thread.
unsafe fn input_context(view: Id) -> Id {
    // SAFETY: an `NSResponder` accessor answering the view's own context.
    unsafe { ffi::msg(view, ffi::sel(c"inputContext")) }
}

/// Lets every input method compose in this view, or only the keyboard layouts
/// — the switch the [module docs](super) argue for.
///
/// Off, `allowedInputSourceLocales` is
/// [`NSAllRomanInputSourcesLocaleIdentifier`](ffi::NSAllRomanInputSourcesLocaleIdentifier)
/// alone, and whatever an input method was composing is discarded first, so
/// a composition cannot outlive the field that started it. On, it is nil,
/// which is the documented "every input source".
///
/// # Safety
///
/// `view` must be a live `NSView` of the class built here, on the main thread,
/// with an autorelease pool in scope.
pub(in super::super) unsafe fn allow_input_methods(view: Id, allowed: bool) {
    // SAFETY: the caller's obligations, forwarded.
    let context = unsafe { input_context(view) };
    if context.is_null() {
        crcbl_core::log::warn!(
            "this view has no input context, so its input method cannot be switched for a text \
             field"
        );
        return;
    }
    let locales = if allowed {
        ptr::null_mut()
    } else {
        let Some(class) = ffi::class(c"NSArray") else {
            return;
        };
        // SAFETY: `discardMarkedText` takes nothing, and on a context with
        // nothing marked does nothing. `arrayWithObject:` answers an
        // autoreleased array holding AppKit's own constant string, valid for
        // the caller's pool.
        unsafe {
            ffi::msg_void(context, ffi::sel(c"discardMarkedText"));
            ffi::msg1(
                class,
                ffi::sel(c"arrayWithObject:"),
                ffi::NSAllRomanInputSourcesLocaleIdentifier,
            )
        }
    };
    // SAFETY: the setter copies the array it is given, and nil is documented.
    unsafe { ffi::msg1_void(context, ffi::sel(c"setAllowedInputSourceLocales:"), locales) };
}

/// Tells the input method that the caret area moved, so it asks
/// `firstRectForCharacterRange:actualRange:` again rather than leaving its
/// windows where the last answer put them.
///
/// # Safety
///
/// `view` must be a live `NSView` of the class built here, on the main thread.
pub(in super::super) unsafe fn invalidate_caret(view: Id) {
    // SAFETY: the caller's obligations, forwarded.
    let context = unsafe { input_context(view) };
    if context.is_null() {
        return;
    }
    // SAFETY: an `NSTextInputContext` method taking nothing.
    unsafe { ffi::msg_void(context, ffi::sel(c"invalidateCharacterCoordinates")) };
}
