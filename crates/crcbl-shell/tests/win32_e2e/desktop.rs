//! The `user32` surface the *suite* needs, as distinct from the backend's.
//!
//! Hand-written here rather than borrowed from `crcbl_shell::win32::ffi`, which
//! is `pub(crate)` — and rightly so. A test that judged the backend by the
//! backend's own ABI table would be grading its own homework; these are the
//! calls an outside observer makes about somebody else's window.
//!
//! Every entry point is wrapped in a safe function, so that the `unsafe` is in
//! one place with its invariant beside it and the tests read as tests.

use core::ffi::c_void;

/// `HWND`.
pub type Handle = *mut c_void;

/// `RECT` — two corners, not an origin and a size.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    /// Left edge.
    pub left: i32,
    /// Top edge.
    pub top: i32,
    /// One past the right edge.
    pub right: i32,
    /// One past the bottom edge.
    pub bottom: i32,
}

impl Rect {
    /// Width in pixels, never negative.
    #[must_use]
    pub const fn width(self) -> i32 {
        if self.right > self.left {
            self.right - self.left
        } else {
            0
        }
    }

    /// Height in pixels, never negative.
    #[must_use]
    pub const fn height(self) -> i32 {
        if self.bottom > self.top {
            self.bottom - self.top
        } else {
            0
        }
    }
}

/// `POINT`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Point {
    /// Horizontal coordinate.
    pub x: i32,
    /// Vertical coordinate.
    pub y: i32,
}

// Both as the SDK lays them out on x64 — the Windows ABI, and the numbers
// `win32::ffi`'s layout test carries for its own copies. The closures name
// every field with no `..` and return them as `i32`s, which pins each
// field's width and fails to compile if a field is added.
const _: () = {
    let _: fn(Rect) -> [i32; 4] = |rect| {
        let Rect {
            left,
            top,
            right,
            bottom,
        } = rect;
        [left, top, right, bottom]
    };
    let _: fn(Point) -> [i32; 2] = |point| {
        let Point { x, y } = point;
        [x, y]
    };
    assert!(size_of::<Rect>() == 16, "RECT");
    assert!(core::mem::offset_of!(Rect, left) == 0);
    assert!(core::mem::offset_of!(Rect, top) == 4);
    assert!(core::mem::offset_of!(Rect, right) == 8);
    assert!(core::mem::offset_of!(Rect, bottom) == 12);
    assert!(size_of::<Point>() == 8, "POINT");
    assert!(core::mem::offset_of!(Point, x) == 0);
    assert!(core::mem::offset_of!(Point, y) == 4);
};

/// `SM_CXSCREEN` — the primary monitor's width.
const SM_CX_SCREEN: i32 = 0;
/// `SM_CYSCREEN`.
const SM_CY_SCREEN: i32 = 1;
/// `SM_XVIRTUALSCREEN`.
const SM_X_VIRTUAL_SCREEN: i32 = 76;
/// `SM_YVIRTUALSCREEN`.
const SM_Y_VIRTUAL_SCREEN: i32 = 77;
/// `SM_CXVIRTUALSCREEN`.
const SM_CX_VIRTUAL_SCREEN: i32 = 78;
/// `SM_CYVIRTUALSCREEN`.
const SM_CY_VIRTUAL_SCREEN: i32 = 79;

/// `SWP_NOMOVE`.
const SWP_NO_MOVE: u32 = 0x0002;
/// `SWP_NOZORDER`.
const SWP_NO_Z_ORDER: u32 = 0x0004;
/// `SWP_NOACTIVATE` — resize it without stealing the foreground, so a resize
/// in one test cannot decide the focus in the next.
const SWP_NO_ACTIVATE: u32 = 0x0010;

/// `QS_ALLINPUT`.
const QS_ALL_INPUT: u32 = 0x04FF;

/// `SPI_GETFOREGROUNDLOCKTIMEOUT`.
const SPI_GET_FOREGROUND_LOCK_TIMEOUT: u32 = 0x2000;
/// `SPI_SETFOREGROUNDLOCKTIMEOUT`.
const SPI_SET_FOREGROUND_LOCK_TIMEOUT: u32 = 0x2001;

/// `USER_DEFAULT_SCREEN_DPI` — the DPI that is 100%.
pub const DEFAULT_DPI: u32 = 96;

#[link(name = "user32")]
unsafe extern "system" {
    fn SetForegroundWindow(hwnd: Handle) -> i32;
    fn GetForegroundWindow() -> Handle;
    fn GetWindowRect(hwnd: Handle, rect: *mut Rect) -> i32;
    fn GetClientRect(hwnd: Handle, rect: *mut Rect) -> i32;
    fn SetWindowPos(
        hwnd: Handle,
        after: Handle,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        flags: u32,
    ) -> i32;
    fn GetSystemMetrics(index: i32) -> i32;
    fn GetDpiForWindow(hwnd: Handle) -> u32;
    fn GetQueueStatus(flags: u32) -> u32;
    fn GetCursorPos(point: *mut Point) -> i32;
    fn SystemParametersInfoW(action: u32, param: u32, value: *mut c_void, ini: u32) -> i32;
    fn GetWindowThreadProcessId(hwnd: Handle, process: *mut u32) -> u32;
    fn AttachThreadInput(attach: u32, attach_to: u32, join: i32) -> i32;
    fn BringWindowToTop(hwnd: Handle) -> i32;
    fn SetFocus(hwnd: Handle) -> Handle;
    fn GetClassNameW(hwnd: Handle, buffer: *mut u16, capacity: i32) -> i32;
    fn ClientToScreen(hwnd: Handle, point: *mut Point) -> i32;
    fn GetWindowTextW(hwnd: Handle, buffer: *mut u16, capacity: i32) -> i32;
    fn WindowFromPoint(point: Point) -> Handle;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetCurrentThreadId() -> u32;
    fn GetCurrentProcessId() -> u32;
}

/// `HKEY_CURRENT_USER`: a predefined key, `(HKEY)(ULONG_PTR)(LONG)0x80000001`,
/// so the 32-bit value is sign-extended into the pointer.
const HKEY_CURRENT_USER: isize = 0x8000_0001_u32 as i32 as isize;
/// `RRF_RT_REG_DWORD` — refuse the read unless the value is a `REG_DWORD`.
const RRF_RT_REG_DWORD: u32 = 0x0000_0010;
/// `ERROR_SUCCESS`.
const ERROR_SUCCESS: i32 = 0;

#[link(name = "advapi32")]
unsafe extern "system" {
    fn RegGetValueW(
        key: *mut c_void,
        sub_key: *const u16,
        value: *const u16,
        flags: u32,
        kind: *mut u32,
        data: *mut c_void,
        size: *mut u32,
    ) -> i32;
}

/// `HKL`.
pub type Layout = *mut c_void;

/// `KLF_NOTELLSHELL` — load the layout without announcing it to the shell's
/// language bar.
const KLF_NO_TELL_SHELL: u32 = 0x0000_0080;

#[link(name = "user32")]
unsafe extern "system" {
    fn LoadKeyboardLayoutW(id: *const u16, flags: u32) -> Layout;
    fn ActivateKeyboardLayout(layout: Layout, flags: u32) -> Layout;
    fn UnloadKeyboardLayout(layout: Layout) -> i32;
    fn GetKeyboardLayoutList(capacity: i32, list: *mut Layout) -> i32;
}

/// A keyboard layout made active on **this thread** for the guard's
/// lifetime, and put back on drop.
///
/// Per-thread on purpose (`ActivateKeyboardLayout` without
/// `KLF_SETFORPROCESS`): only the thread pumping the test window translates
/// keys through it, so the developer's own typing elsewhere is untouched.
/// The layout is unloaded again only if it was not already in the user's
/// list, so running the suite never removes a layout somebody chose.
pub struct ThreadLayout {
    previous: Layout,
    loaded: Option<Layout>,
}

impl ThreadLayout {
    /// Activates the layout named by `id`, a KLID such as `"00020409"`, or
    /// `None` if the system does not have it.
    #[must_use]
    pub fn activate(id: &str) -> Option<Self> {
        let before = layouts();
        let wide: Vec<u16> = id.encode_utf16().chain([0]).collect();
        // SAFETY: `wide` is a live NUL-terminated UTF-16 KLID; the call
        // reads it and returns a handle or null.
        let layout = unsafe { LoadKeyboardLayoutW(wide.as_ptr(), KLF_NO_TELL_SHELL) };
        if layout.is_null() {
            return None;
        }
        // SAFETY: a layout handle the call above returned, activated for the
        // calling thread only.
        let previous = unsafe { ActivateKeyboardLayout(layout, 0) };
        let loaded = (!before.contains(&layout)).then_some(layout);
        Some(Self { previous, loaded })
    }
}

impl Drop for ThreadLayout {
    fn drop(&mut self) {
        // SAFETY: the handle `ActivateKeyboardLayout` reported as active
        // before, which is still loaded because nothing here unloaded it.
        unsafe { ActivateKeyboardLayout(self.previous, 0) };
        if let Some(layout) = self.loaded {
            // SAFETY: a layout this guard loaded and that is no longer
            // active on this thread.
            unsafe { UnloadKeyboardLayout(layout) };
        }
    }
}

/// Every layout currently loaded for this session.
fn layouts() -> Vec<Layout> {
    // SAFETY: a zero capacity with a null list asks only for the count.
    let count = unsafe { GetKeyboardLayoutList(0, core::ptr::null_mut()) };
    let mut list = vec![core::ptr::null_mut(); usize::try_from(count).unwrap_or(0)];
    // SAFETY: `list` holds exactly `count` writable handles.
    let written = unsafe { GetKeyboardLayoutList(count, list.as_mut_ptr()) };
    list.truncate(usize::try_from(written).unwrap_or(0));
    list
}

/// `COMPOSITIONFORM`, read back to check where the input method was told
/// to put its window.
#[cfg(feature = "win32-ime-e2e")]
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct CompositionForm {
    /// `CFS_*`.
    pub style: u32,
    /// The window's top-left, in client coordinates.
    pub position: Point,
    /// The area, in client coordinates.
    pub area: Rect,
}

/// `IME_CMODE_NATIVE | IME_CMODE_FULLSHAPE` — hiragana, the mode in which
/// typing `k` `a` composes `か`.
#[cfg(feature = "win32-ime-e2e")]
const IME_HIRAGANA: u32 = 0x0001 | 0x0008;

#[cfg(feature = "win32-ime-e2e")]
#[link(name = "imm32")]
unsafe extern "system" {
    fn ImmGetContext(hwnd: Handle) -> *mut c_void;
    fn ImmReleaseContext(hwnd: Handle, context: *mut c_void) -> i32;
    fn ImmSetOpenStatus(context: *mut c_void, open: i32) -> i32;
    fn ImmSetConversionStatus(context: *mut c_void, conversion: u32, sentence: u32) -> i32;
    fn ImmGetConversionStatus(
        context: *mut c_void,
        conversion: *mut u32,
        sentence: *mut u32,
    ) -> i32;
    fn ImmGetCompositionWindow(context: *mut c_void, form: *mut CompositionForm) -> i32;
}

/// `SPI_GETTHREADLOCALINPUTSETTINGS`.
#[cfg(feature = "win32-ime-e2e")]
const SPI_GET_THREAD_LOCAL_INPUT_SETTINGS: u32 = 0x104E;
/// `SPI_SETTHREADLOCALINPUTSETTINGS`.
#[cfg(feature = "win32-ime-e2e")]
const SPI_SET_THREAD_LOCAL_INPUT_SETTINGS: u32 = 0x104F;

/// Per-thread input languages, switched on for the guard's lifetime and put
/// back on drop.
///
/// Since Windows 8 the input method is per user unless "use a different
/// input method for each app window" is on, and a Text Services Framework
/// input method such as the Japanese IME is only activated for a thread
/// that switches language while that setting is on — a plain layout (the
/// dead-key test's US-International) switches either way. `fWinIni` is zero,
/// so the change is for this session only and is never written to the
/// user's profile, the same terms as [`unlock_foreground`].
#[cfg(feature = "win32-ime-e2e")]
pub struct ThreadLocalInput {
    previous: i32,
}

#[cfg(feature = "win32-ime-e2e")]
impl ThreadLocalInput {
    /// Turns per-thread input languages on.
    #[must_use]
    pub fn enable() -> Self {
        let mut previous: i32 = 0;
        // SAFETY: `previous` is a live `BOOL` this action writes into.
        unsafe {
            SystemParametersInfoW(
                SPI_GET_THREAD_LOCAL_INPUT_SETTINGS,
                0,
                (&raw mut previous).cast::<c_void>(),
                0,
            );
        }
        Self::set(true);
        Self { previous }
    }

    fn set(on: bool) {
        // SAFETY: the set action takes the value **in** `pvParam`, as a
        // provenance-free integer, and reads no memory of ours.
        unsafe {
            SystemParametersInfoW(
                SPI_SET_THREAD_LOCAL_INPUT_SETTINGS,
                0,
                core::ptr::without_provenance_mut(usize::from(on)),
                0,
            );
        }
    }
}

#[cfg(feature = "win32-ime-e2e")]
impl Drop for ThreadLocalInput {
    fn drop(&mut self) {
        Self::set(self.previous != 0);
    }
}

/// Opens the window's input method in hiragana mode, answering whether it
/// took: an input context exists, it opened, and the conversion mode
/// reads back as asked.
#[cfg(feature = "win32-ime-e2e")]
#[must_use]
pub fn open_hiragana(hwnd: Handle) -> bool {
    // SAFETY: `hwnd` is a window this process created, on its own thread.
    let context = unsafe { ImmGetContext(hwnd) };
    if context.is_null() {
        return false;
    }
    let mut conversion = 0;
    let mut sentence = 0;
    // SAFETY: the context taken above; the two out-pointers are live
    // `DWORD`s. The sentence mode is read and written back unchanged.
    let took = unsafe {
        ImmGetConversionStatus(context, &raw mut conversion, &raw mut sentence);
        ImmSetOpenStatus(context, 1) != 0
            && ImmSetConversionStatus(context, IME_HIRAGANA, sentence) != 0
            && ImmGetConversionStatus(context, &raw mut conversion, &raw mut sentence) != 0
    };
    // SAFETY: releasing the context taken above, once.
    unsafe { ImmReleaseContext(hwnd, context) };
    took && conversion & IME_HIRAGANA == IME_HIRAGANA
}

#[cfg(feature = "win32-ime-e2e")]
#[link(name = "user32")]
unsafe extern "system" {
    fn EnumWindows(
        callback: unsafe extern "system" fn(Handle, isize) -> i32,
        context: isize,
    ) -> i32;
    fn IsWindowVisible(hwnd: Handle) -> i32;
}

/// The visible top-level windows of this process that are an input
/// method's own composition window, described for the failure message.
///
/// `MSCTFIME Composition` is the class the TSF bridge gives the window it
/// draws the reading in (pikr's report on 0.8.1); a field that draws its
/// own pre-edit must leave none showing. Every visible window of this
/// process whose class names a composition window is counted, so a
/// differently prefixed class from another input method is caught too.
#[cfg(feature = "win32-ime-e2e")]
#[must_use]
pub fn composition_windows_showing() -> Vec<String> {
    unsafe extern "system" fn collect(hwnd: Handle, context: isize) -> i32 {
        // SAFETY: `context` is the `&mut Vec<Handle>` `EnumWindows` was
        // handed below, live for the whole enumeration.
        let found = unsafe { &mut *(context as *mut Vec<Handle>) };
        let mut process: u32 = 0;
        // SAFETY: a window handle by value; the out-pointer is a live
        // `DWORD`; `IsWindowVisible` takes the handle by value.
        let ours = unsafe {
            GetWindowThreadProcessId(hwnd, &raw mut process);
            process == GetCurrentProcessId() && IsWindowVisible(hwnd) != 0
        };
        if ours {
            found.push(hwnd);
        }
        1
    }
    let mut visible: Vec<Handle> = Vec::new();
    // SAFETY: the callback reads `context` only as the vector passed here,
    // which outlives the call.
    unsafe { EnumWindows(collect, (&raw mut visible) as isize) };
    visible
        .into_iter()
        .filter(|&hwnd| {
            // SAFETY: as in `describe`.
            let class = text(|buffer, capacity| unsafe { GetClassNameW(hwnd, buffer, capacity) });
            class.contains("Composition")
        })
        .map(describe)
        .collect()
}

/// Where the window's input method was last told to put its composition
/// window, or `None` without an input context.
#[cfg(feature = "win32-ime-e2e")]
#[must_use]
pub fn composition_window(hwnd: Handle) -> Option<CompositionForm> {
    // SAFETY: as in `open_hiragana`.
    let context = unsafe { ImmGetContext(hwnd) };
    if context.is_null() {
        return None;
    }
    let mut form = CompositionForm::default();
    // SAFETY: `form` is a live, initialised `COMPOSITIONFORM` the call
    // writes into.
    let read = unsafe { ImmGetCompositionWindow(context, &raw mut form) } != 0;
    // SAFETY: releasing the context taken above, once.
    unsafe { ImmReleaseContext(hwnd, context) };
    read.then_some(form)
}

/// Whether the user has reversed the mouse wheel in Settings.
///
/// Windows 11's "Scroll direction" setting stores
/// `ReverseMouseWheelDirection` under `HKCU\Control Panel\Mouse`, and the
/// system applies it **before** a wheel message reaches any window, injected
/// input included: a `SendInput` notch away from the user arrives as a
/// negative `WM_MOUSEWHEEL`. A backend that passes the sign through is
/// honouring the user's choice, so the expectation has to follow the setting
/// rather than assume its default. Absent on a stock install, and so on CI's
/// runner, which reads as not reversed.
#[must_use]
pub fn wheel_reversed() -> bool {
    let sub_key: Vec<u16> = "Control Panel\\Mouse\0".encode_utf16().collect();
    let value: Vec<u16> = "ReverseMouseWheelDirection\0".encode_utf16().collect();
    let mut data: u32 = 0;
    let mut size = u32::try_from(size_of::<u32>()).expect("a DWORD's size fits a DWORD");
    // SAFETY: both names are live, NUL-terminated UTF-16 buffers;
    // `RRF_RT_REG_DWORD` makes the call refuse any value that is not exactly
    // a `DWORD`, so it writes at most the four bytes `size` announces into
    // `data`, and a null type pointer is documented as "do not report it".
    let status = unsafe {
        RegGetValueW(
            core::ptr::without_provenance_mut(HKEY_CURRENT_USER as usize),
            sub_key.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_DWORD,
            core::ptr::null_mut(),
            (&raw mut data).cast::<c_void>(),
            &raw mut size,
        )
    };
    status == ERROR_SUCCESS && data != 0
}

/// Takes the foreground the way a test harness has to, and answers whether
/// this window now has it.
///
/// # The foreground lock, and why a bare `SetForegroundWindow` is not enough
///
/// The first CI run of this suite failed three tests identically: twenty
/// seconds of asking, a drained queue, and the foreground still on `0x10200`
/// — a window belonging to the job's own console rather than to any of these
/// tests. That is **Windows' foreground lock** doing exactly what it is for.
/// `SetForegroundWindow` is granted only to a process that already owns the
/// foreground, was started by the process that does, received the last input
/// event, or is asking after the lock timeout has expired with no user input
/// at all. Under `nextest` every test is its own short-lived process running
/// serially, so the *first* one to ask may well qualify — the job had been
/// compiling silently for minutes, so the timeout had expired — and every
/// later one is asking a few seconds after the previous test injected input,
/// which restarts that clock and hands the qualification to nobody.
///
/// # The two levers, and both are pulled
///
/// * [`unlock_foreground`] sets the lock timeout to zero, which removes the
///   "following user input" window the grant is refused inside of. It is
///   itself refusable, which is why it is not the only lever.
/// * **`AttachThreadInput` against the thread that owns the current
///   foreground window.** Attaching merges the two threads' input queues, so
///   for the length of the attachment this thread *is* part of the
///   foreground queue and the grant is not a request. `BringWindowToTop`
///   raises the window out from under whatever was covering it and `SetFocus`
///   moves the keyboard within the shared queue, which is the state that
///   survives the detach.
///
/// The attachment is held across three calls and no longer. Attaching to a
/// thread that has stopped pumping is a documented way to hang, and the
/// runner's console is a thread this suite does not control.
///
/// Neither lever is in `src/win32/`, and that is deliberate: **a game does
/// not get to steal the focus.** Everything here is what an automated
/// *harness* does to arrange a precondition a human would have arranged by
/// clicking, and a backend that knew how to do it would be a backend that
/// could do it to a user.
///
/// Called once per turn of a poll rather than once, because a single refusal
/// must not decide a test, and judged by [`foreground_window`] rather than by
/// any return value.
#[must_use]
pub fn take_foreground(hwnd: Handle) -> bool {
    let front = foreground_window();
    if front == hwnd {
        return true;
    }
    // SAFETY: a window handle by value and a null out-pointer, which the
    // call documents as "do not report the process".
    let theirs = unsafe { GetWindowThreadProcessId(front, core::ptr::null_mut()) };
    // SAFETY: reads the calling thread's own id and cannot fail.
    let ours = unsafe { GetCurrentThreadId() };
    // SAFETY: two thread ids by value. Attaching this thread to the
    // foreground one shares their input state; it is undone below on every
    // path, and is skipped entirely when there is no other thread to attach
    // to.
    let attached =
        theirs != 0 && theirs != ours && unsafe { AttachThreadInput(ours, theirs, 1) } != 0;
    // SAFETY: three window-station calls taking this process's own window by
    // value. None reads memory of ours.
    unsafe {
        BringWindowToTop(hwnd);
        SetForegroundWindow(hwnd);
        SetFocus(hwnd);
    }
    if attached {
        // SAFETY: the same two ids, undoing the attachment made above.
        unsafe { AttachThreadInput(ours, theirs, 0) };
    }
    foreground_window() == hwnd
}

/// Sets the foreground lock timeout, answering the value that was there
/// before so a caller can put it back.
///
/// `fWinIni` is zero on purpose: the change is wanted for this session and
/// not written into the user's profile or broadcast to every window on the
/// desktop. A CI runner is thrown away afterwards; a developer running this
/// suite on their own machine is not, and [`Session`](super::harness::Session) puts
/// the old value back on the way out.
///
/// `None` means the system refused to say what the old value was, which is
/// itself worth printing — the set is documented as being available only to
/// a process that could already take the foreground, so a refusal here is
/// the first thing to look at when [`take_foreground`] never takes.
pub fn unlock_foreground(timeout_ms: u32) -> Option<u32> {
    let mut previous: u32 = 0;
    // SAFETY: `previous` is a live, initialised `DWORD` and this action
    // documents `pvParam` as pointing at one. `uiParam` must be zero.
    let read = unsafe {
        SystemParametersInfoW(
            SPI_GET_FOREGROUND_LOCK_TIMEOUT,
            0,
            (&raw mut previous).cast::<c_void>(),
            0,
        )
    };
    // SAFETY: the *set* action takes the new value **in** `pvParam` rather
    // than through it — the pointer is never dereferenced — which is why
    // this one is a provenance-free integer and not a borrow.
    unsafe {
        SystemParametersInfoW(
            SPI_SET_FOREGROUND_LOCK_TIMEOUT,
            0,
            core::ptr::without_provenance_mut(timeout_ms as usize),
            0,
        )
    };
    (read != 0).then_some(previous)
}

/// The foreground lock timeout the system reports right now, in
/// milliseconds.
///
/// Only ever read into a failure message, and it is the one number that says
/// whether the lock is still the reason: a zero here with the foreground
/// still somewhere else means the refusal is not the timeout, and every
/// other value means [`unlock_foreground`] was refused.
#[must_use]
pub fn foreground_lock_timeout() -> Option<u32> {
    let mut timeout: u32 = 0;
    // SAFETY: as in `unlock_foreground`'s read above.
    let read = unsafe {
        SystemParametersInfoW(
            SPI_GET_FOREGROUND_LOCK_TIMEOUT,
            0,
            (&raw mut timeout).cast::<c_void>(),
            0,
        )
    };
    (read != 0).then_some(timeout)
}

/// A window named the way a person reading a CI log can act on.
///
/// The handle alone is what made the first failure diagnosable in one round
/// — `0x10200` was the same window every time and was not ours — and it is
/// still printed. What it could not say is *whose* window it is, which took
/// a guess; the class and the title say it outright, and the thread and
/// process ids say whether it belongs to this process at all.
#[must_use]
pub fn describe(hwnd: Handle) -> String {
    if hwnd.is_null() {
        return "0x0 (there is no foreground window at all)".to_owned();
    }
    let mut process: u32 = 0;
    // SAFETY: a window handle by value and a live `DWORD` the call writes
    // the owning process id into.
    let thread = unsafe { GetWindowThreadProcessId(hwnd, &raw mut process) };
    format!(
        "{hwnd:?} class {:?} title {:?} thread {thread} process {process}",
        // SAFETY of both: each call writes at most `capacity` UTF-16 units
        // into a buffer of that length and answers how many it wrote.
        text(|buffer, capacity| unsafe { GetClassNameW(hwnd, buffer, capacity) }),
        text(|buffer, capacity| unsafe { GetWindowTextW(hwnd, buffer, capacity) }),
    )
}

/// This process, for comparing against [`describe`]'s answer.
#[must_use]
pub fn ours() -> String {
    // SAFETY: both read the caller's own identity and cannot fail.
    unsafe {
        format!(
            "thread {} process {}",
            GetCurrentThreadId(),
            GetCurrentProcessId()
        )
    }
}

/// Runs a `GetClassNameW`-shaped call and decodes what it wrote.
fn text(fill: impl FnOnce(*mut u16, i32) -> i32) -> String {
    /// Longer than any window class or a title worth printing.
    const CAPACITY: usize = 256;
    let mut buffer = [0u16; CAPACITY];
    let written = fill(
        buffer.as_mut_ptr(),
        i32::try_from(CAPACITY).expect("a small constant"),
    );
    let written = usize::try_from(written).unwrap_or(0).min(CAPACITY);
    String::from_utf16_lossy(&buffer[..written])
}

/// The window the session's input stream is currently pointed at.
#[must_use]
pub fn foreground_window() -> Handle {
    // SAFETY: a handle by value; the call only reads window-station state.
    unsafe { GetForegroundWindow() }
}

/// The window's outer rectangle, frame included, in desktop coordinates.
#[must_use]
pub fn window_rect(hwnd: Handle) -> Rect {
    let mut rect = Rect::default();
    // SAFETY: `rect` is a live, initialised `RECT` the call writes into.
    unsafe { GetWindowRect(hwnd, &raw mut rect) };
    rect
}

/// The window's client rectangle, which is always at the origin.
#[must_use]
pub fn client_rect(hwnd: Handle) -> Rect {
    let mut rect = Rect::default();
    // SAFETY: `rect` is a live, initialised `RECT` the call writes into.
    unsafe { GetClientRect(hwnd, &raw mut rect) };
    rect
}

/// Resizes a window from outside the shell, without moving or activating it.
pub fn resize(hwnd: Handle, width: i32, height: i32) {
    // SAFETY: a window of this process, from the thread that created it.
    // `SWP_NOMOVE` makes the position arguments unused and the null
    // insert-after handle is unused under `SWP_NOZORDER`.
    unsafe {
        SetWindowPos(
            hwnd,
            core::ptr::null_mut(),
            0,
            0,
            width,
            height,
            SWP_NO_MOVE | SWP_NO_Z_ORDER | SWP_NO_ACTIVATE,
        )
    };
}

/// The whole desktop as one rectangle.
///
/// The origin is read rather than assumed to be zero: a monitor to the left
/// of the primary puts the virtual screen's left edge at a negative
/// coordinate, and a test that assumed the origin would pass on a runner
/// with one display and fail on a developer's desk.
#[must_use]
pub fn virtual_screen() -> Rect {
    // SAFETY: four metric queries by value; each reads no memory of ours and
    // answers zero for an index it does not know.
    unsafe {
        let left = GetSystemMetrics(SM_X_VIRTUAL_SCREEN);
        let top = GetSystemMetrics(SM_Y_VIRTUAL_SCREEN);
        Rect {
            left,
            top,
            right: left + GetSystemMetrics(SM_CX_VIRTUAL_SCREEN),
            bottom: top + GetSystemMetrics(SM_CY_VIRTUAL_SCREEN),
        }
    }
}

/// The primary monitor's size in pixels: the extent a `MOUSEEVENTF_ABSOLUTE`
/// move without `MOUSEEVENTF_VIRTUALDESK` is normalized over.
#[must_use]
pub fn primary_screen() -> (i32, i32) {
    // SAFETY: two metric queries by value; each reads no memory of ours.
    unsafe {
        (
            GetSystemMetrics(SM_CX_SCREEN),
            GetSystemMetrics(SM_CY_SCREEN),
        )
    }
}

/// The window's DPI, as the system reports it to anyone who asks.
#[must_use]
pub fn dpi(hwnd: Handle) -> u32 {
    // SAFETY: a window handle by value; the call only reads.
    unsafe { GetDpiForWindow(hwnd) }
}

/// Which kinds of message this thread's queue holds, as `QS_*` bits.
///
/// Only ever read into a failure message. A test that timed out waiting for
/// an injected keystroke and printed only a duration costs a whole CI round
/// trip; one that prints the queue word says whether anything arrived at all.
#[must_use]
pub fn queue_status() -> u32 {
    // SAFETY: reading the calling thread's own queue state. The call takes
    // no pointers and has no failure mode.
    unsafe { GetQueueStatus(QS_ALL_INPUT) }
}

/// A client-area point of `hwnd` in desktop coordinates, which is what a
/// touch injected from another process is addressed by.
#[must_use]
pub fn client_to_screen(hwnd: Handle, x: i32, y: i32) -> Point {
    let mut point = Point { x, y };
    // SAFETY: `point` is a live, initialised `POINT` converted in place, and
    // `hwnd` is a window this process created and has not destroyed.
    unsafe { ClientToScreen(hwnd, &raw mut point) };
    point
}

/// The window the system would give the pointer at a desktop point: the
/// hit test a click goes through, window regions included, asked without
/// moving the pointer.
#[must_use]
pub fn window_at(point: Point) -> Handle {
    // SAFETY: a `POINT` by value; the call only reads window-station
    // state, and answers null where there is no window.
    unsafe { WindowFromPoint(point) }
}

/// Where the cursor is, in desktop coordinates.
#[must_use]
pub fn cursor_position() -> Point {
    let mut point = Point::default();
    // SAFETY: `point` is a live, initialised `POINT` the call writes into.
    unsafe { GetCursorPos(&raw mut point) };
    point
}

/// `WM_CLOSE`.
const WM_CLOSE: u32 = 0x0010;

#[link(name = "user32")]
unsafe extern "system" {
    fn IsHungAppWindow(hwnd: Handle) -> i32;
    fn PostMessageW(hwnd: Handle, message: u32, wparam: usize, lparam: isize) -> i32;
}

/// Whether the desktop has judged the window's thread hung — the verdict
/// that ghosts it as "Not Responding".
///
/// Takes the handle as an address, because the question is asked from a
/// thread other than the window's, the way the desktop asks it, and a raw
/// pointer is not `Send`.
#[must_use]
pub fn is_hung(hwnd: usize) -> bool {
    // SAFETY: a window handle by value; the call only reads, and answers
    // `FALSE` for a handle that is not a window.
    unsafe { IsHungAppWindow(core::ptr::with_exposed_provenance_mut(hwnd)) != 0 }
}

/// Posts `WM_CLOSE`, as the title bar's close button ends up doing.
pub fn post_close(hwnd: Handle) {
    // SAFETY: a window this process created and has not destroyed; posting
    // only queues the message.
    let posted = unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
    assert_ne!(posted, 0, "PostMessageW(WM_CLOSE) was refused");
}
