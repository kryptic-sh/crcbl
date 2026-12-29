//! Win32 input method (IME) composition, commit, enablement, and placement helpers.

use core::ptr;

use crate::ShellError;

use super::super::ffi::{
    self,
    Handle,
    Point,
    Rect,
    value,
};

/// The window's input context for the length of `use_it`, released after.
///
/// `None` when the thread has none, which is what a window without an input
/// method looks like.
fn with_input_context<T>(hwnd: Handle, use_it: impl FnOnce(Handle) -> T) -> Option<T> {
    // SAFETY: `hwnd` is a live window of this shell, on its own thread.
    let context = unsafe { ffi::ImmGetContext(hwnd) };
    if context.is_null() {
        return None;
    }
    let answer = use_it(context);
    // SAFETY: the context this function took for this window, released once.
    unsafe { ffi::ImmReleaseContext(hwnd, context) };
    Some(answer)
}

/// The composition string in progress, as UTF-16 code units, and the input
/// method's cursor within it as a code unit index.
///
/// Empty when there is no input context or nothing composed. Called from the
/// window procedure, because the string belongs to the input context as it is
/// during this message; see [`Preedit`](super::super::proc::Preedit).
pub(in super::super) fn composition(hwnd: Handle) -> (Vec<u16>, Option<usize>) {
    with_input_context(hwnd, |context| {
        let units = composition_string(context, value::GCS_COMP_STR);
        // SAFETY: `GCS_CURSORPOS` answers in the return value and writes
        // nothing, so a null buffer is what it takes.
        let cursor = unsafe {
            ffi::ImmGetCompositionStringW(context, value::GCS_CURSOR_POS, ptr::null_mut(), 0)
        };
        (units, usize::try_from(cursor).ok())
    })
    .unwrap_or_default()
}

/// The string the composition committed, as UTF-16 code units; empty when
/// there is no input context or no result.
///
/// Read here rather than left to the default handler, which would turn it into
/// `WM_IME_CHAR` and `WM_CHAR` but also show the input method's own
/// composition window; see the `WM_IME_COMPOSITION` arm in
/// [`proc`](super::super::proc).
pub(in super::super) fn composition_result(hwnd: Handle) -> Vec<u16> {
    with_input_context(hwnd, |context| {
        composition_string(context, value::GCS_RESULT_STR)
    })
    .unwrap_or_default()
}

/// One of the input context's strings — `GCS_COMPSTR` or `GCS_RESULTSTR` — as
/// UTF-16 code units, or empty if the input method refuses the read.
fn composition_string(context: ffi::Handle, index: u32) -> Vec<u16> {
    // SAFETY: a null buffer with a zero size asks only for the size in bytes; a
    // negative answer is an `IMM_ERROR_*`.
    let answer = unsafe { ffi::ImmGetCompositionStringW(context, index, ptr::null_mut(), 0) };
    let Ok(bytes) = u32::try_from(answer) else {
        crcbl_core::log::debug!("the size of input method string {index:#x} was refused: {answer}");
        return Vec::new();
    };
    // Rounded up, so an odd answer cannot have the call write a byte past the
    // buffer.
    let mut units = vec![0u16; (bytes as usize).div_ceil(size_of::<u16>())];
    // SAFETY: `units` holds at least `bytes` bytes, which is the size the call
    // is told it may write.
    let copied =
        unsafe { ffi::ImmGetCompositionStringW(context, index, units.as_mut_ptr().cast(), bytes) };
    let Ok(copied) = usize::try_from(copied) else {
        crcbl_core::log::debug!("input method string {index:#x} was refused: {copied}");
        return Vec::new();
    };
    units.truncate(copied / size_of::<u16>());
    units
}

/// Turns the input method on or off for `hwnd`: its thread's default input
/// context back, or no context at all, which is how a window keeps the input
/// method out of its keys. See
/// [`Shell::set_text_input`](crate::Shell::set_text_input).
///
/// # Errors
///
/// [`ShellError::Backend`] if the system refuses, which it does only for a
/// window that is not this thread's.
pub(in super::super) fn enable_ime(hwnd: Handle, enabled: bool) -> Result<(), ShellError> {
    let flags = if enabled { value::IACE_DEFAULT } else { 0 };
    // SAFETY: a live window of this shell, on its own thread; a null context
    // is what the call takes with either flag.
    if unsafe { ffi::ImmAssociateContextEx(hwnd, ptr::null_mut(), flags) } == 0 {
        return Err(ShellError::Backend(format!(
            "ImmAssociateContextEx refused to turn the input method {}",
            if enabled { "on" } else { "off" }
        )));
    }
    Ok(())
}

/// Puts the input method's composition window at `area`'s top-left and opens
/// its candidate list beside `area` without covering it, or hands placement
/// back to the input method with `None`.
///
/// Both forms are in client coordinates. The candidate list has no documented
/// "default" style to return to, so `None` resets the composition window only;
/// the next composition's candidate list opens where the input method chooses
/// once no area is restated at its start.
pub(in super::super) fn place_ime(hwnd: Handle, area: Option<Rect>) {
    with_input_context(hwnd, |context| {
        let Some(area) = area else {
            let form = ffi::CompositionForm {
                dw_style: value::CFS_DEFAULT,
                ..ffi::CompositionForm::default()
            };
            // SAFETY: a live, initialised form the call reads and does not
            // retain, on this window's own context.
            unsafe { ffi::ImmSetCompositionWindow(context, &raw const form) };
            return;
        };
        let composition = ffi::CompositionForm {
            dw_style: value::CFS_POINT,
            pt_current_pos: Point {
                x: area.left,
                y: area.top,
            },
            rc_area: area,
        };
        let candidates = ffi::CandidateForm {
            dw_index: 0,
            dw_style: value::CFS_EXCLUDE,
            pt_current_pos: Point {
                x: area.left,
                y: area.bottom,
            },
            rc_area: area,
        };
        // SAFETY: two live, initialised forms the calls read and do not
        // retain, on this window's own context.
        unsafe {
            ffi::ImmSetCompositionWindow(context, &raw const composition);
            ffi::ImmSetCandidateWindow(context, &raw const candidates);
        }
    });
}
