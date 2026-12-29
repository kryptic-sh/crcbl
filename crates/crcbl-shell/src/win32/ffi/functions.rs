//! Linked Win32 API declarations and small helpers over them.

#[cfg(target_os = "windows")]
use core::ffi::c_void;

#[cfg(target_os = "windows")]
use super::{
    AppBarData,
    Bool32,
    CandidateForm,
    CompositionForm,
    DevModeW,
    DisplayConfigDeviceInfoHeader,
    DisplayConfigModeInfo,
    DisplayConfigPathInfo,
    EnumResNameProc,
    Handle,
    Lparam,
    Lresult,
    MonitorEnumProc,
    MonitorInfoExW,
    Msg,
    Point,
    RawInputDevice,
    Rect,
    TrackMouse,
    WindowPlacement,
    WndClassExW,
    Wparam,
};

// The `user32` surface: window classes, windows, messages, monitors and DPI.
#[cfg(target_os = "windows")]
#[link(name = "user32")]
unsafe extern "system" {
    pub fn RegisterClassExW(class: *const WndClassExW) -> u16;
    pub fn CreateWindowExW(
        ex_style: u32,
        class_name: *const u16,
        window_name: *const u16,
        style: u32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        parent: Handle,
        menu: Handle,
        instance: Handle,
        param: *mut c_void,
    ) -> Handle;
    pub fn DestroyWindow(hwnd: Handle) -> Bool32;
    pub fn DefWindowProcW(hwnd: Handle, message: u32, w_param: Wparam, l_param: Lparam) -> Lresult;
    pub fn GetWindowLongPtrW(hwnd: Handle, index: i32) -> isize;
    pub fn SetWindowLongPtrW(hwnd: Handle, index: i32, value: isize) -> isize;
    pub fn ShowWindow(hwnd: Handle, command: i32) -> Bool32;
    pub fn IsWindowVisible(hwnd: Handle) -> Bool32;
    pub fn IsIconic(hwnd: Handle) -> Bool32;
    pub fn SetWindowTextW(hwnd: Handle, text: *const u16) -> Bool32;
    pub fn SetWindowPos(
        hwnd: Handle,
        insert_after: Handle,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        flags: u32,
    ) -> Bool32;
    pub fn GetWindowPlacement(hwnd: Handle, placement: *mut WindowPlacement) -> Bool32;
    pub fn SetWindowPlacement(hwnd: Handle, placement: *const WindowPlacement) -> Bool32;
    pub fn GetClientRect(hwnd: Handle, rect: *mut Rect) -> Bool32;
    pub fn AdjustWindowRectExForDpi(
        rect: *mut Rect,
        style: u32,
        menu: Bool32,
        ex_style: u32,
        dpi: u32,
    ) -> Bool32;
    pub fn PeekMessageW(
        message: *mut Msg,
        hwnd: Handle,
        filter_min: u32,
        filter_max: u32,
        remove: u32,
    ) -> Bool32;
    /// Turns a virtual-key message into the `WM_CHAR` the layout says it
    /// produces, and posts it back to the front of this thread's queue.
    ///
    /// **The one call in the pump that is not about delivery.** A `WM_KEYDOWN`
    /// says which key went down; the *character* it produces — dead keys
    /// composed, AltGr applied, an IME's committed string — exists only because
    /// this ran. Without it `WM_CHAR` is never generated for a real keystroke
    /// and the whole [`Char`](super::super::events::RawEvent::Char) path is
    /// unreachable, however well tested it is by hand.
    pub fn TranslateMessage(message: *const Msg) -> Bool32;
    pub fn DispatchMessageW(message: *const Msg) -> Lresult;
    // `WM_SETICON`, which has no function of its own. The tests also send the
    // two synchronous messages this backend answers — `WM_GETMINMAXINFO` and
    // `WM_SIZING` — which are otherwise only sent by a user dragging a window
    // edge, which CI cannot do. Sending them by hand is what makes the
    // constraint path testable at all.
    pub fn SendMessageW(hwnd: Handle, message: u32, w_param: Wparam, l_param: Lparam) -> Lresult;
    // Test-only: a message *posted* rather than sent is the one a wait's own
    // drain dispatches, which is the case `Win32Shell::wait` returns
    // `Wake::Recorded` for.
    #[cfg(test)]
    pub fn PostMessageW(hwnd: Handle, message: u32, w_param: Wparam, l_param: Lparam) -> Bool32;
    pub fn MsgWaitForMultipleObjectsEx(
        count: u32,
        handles: *const Handle,
        milliseconds: u32,
        wake_mask: u32,
        flags: u32,
    ) -> u32;
    // Test-only, like `SendMessageW` above and for a related reason: outside a
    // test nothing knows what the queue *should* hold, so a `QS_*` reading
    // answers no question the backend can act on. Inside one it is how a wait
    // that woke when the queue was known to be empty explains itself. The high
    // word is "there is a message now", the low word "there has been one since
    // you last looked" — the distinction `MWMO_INPUTAVAILABLE` turns on.
    #[cfg(test)]
    pub fn GetQueueStatus(flags: u32) -> u32;
    pub fn MonitorFromWindow(hwnd: Handle, flags: u32) -> Handle;
    pub fn MonitorFromPoint(point: Point, flags: u32) -> Handle;
    // Where the frame is, for building an input region in window coordinates;
    // also how tests read back where a panel landed.
    pub fn GetWindowRect(hwnd: Handle, rect: *mut Rect) -> Bool32;
    pub fn EnumDisplayMonitors(
        hdc: Handle,
        clip: *const Rect,
        callback: MonitorEnumProc,
        data: Lparam,
    ) -> Bool32;
    pub fn GetMonitorInfoW(monitor: Handle, info: *mut MonitorInfoExW) -> Bool32;
    pub fn EnumDisplaySettingsW(device: *const u16, mode: u32, dev_mode: *mut DevModeW) -> Bool32;
    // The exact refresh rate: `QueryDisplayConfig`'s `DISPLAYCONFIG_RATIONAL`
    // carries 60000/1001 where `EnumDisplaySettingsW` reports the integer 60.
    // `GetDisplayConfigBufferSizes` sizes the two arrays the query fills, and
    // `DisplayConfigGetDeviceInfo` names each path's source so a monitor's
    // `\\.\DISPLAYn` can be matched to its mode.
    pub fn GetDisplayConfigBufferSizes(
        flags: u32,
        path_count: *mut u32,
        mode_count: *mut u32,
    ) -> i32;
    pub fn QueryDisplayConfig(
        flags: u32,
        path_count: *mut u32,
        paths: *mut DisplayConfigPathInfo,
        mode_count: *mut u32,
        modes: *mut DisplayConfigModeInfo,
        topology: *mut u32,
    ) -> i32;
    pub fn DisplayConfigGetDeviceInfo(request: *mut DisplayConfigDeviceInfoHeader) -> i32;
    pub fn GetDpiForWindow(hwnd: Handle) -> u32;
    pub fn SetProcessDpiAwarenessContext(context: isize) -> Bool32;
    pub fn LoadCursorW(instance: Handle, name: usize) -> Handle;
    // The time of the message currently being processed, on the same
    // `GetTickCount` clock as `Msg::time`. A window procedure is not handed its
    // message's `MSG`, so this is the only way to stamp an event from inside
    // one — see `TimeBase`.
    pub fn GetMessageTime() -> i32;
    pub fn TrackMouseEvent(track: *mut TrackMouse) -> Bool32;
    pub fn SetCapture(hwnd: Handle) -> Handle;
    pub fn ReleaseCapture() -> Bool32;
    // A null rectangle *releases* the clip, which is the call that must run
    // when a window loses focus. See `input` for why that is not optional.
    pub fn ClipCursor(rect: *const Rect) -> Bool32;
    // Test-only: the clip is otherwise invisible from inside the process that
    // set it, and "the pointer is confined" is a claim about the *system's*
    // state rather than about a field this backend keeps. Reading it back is
    // what makes the confinement tests able to fail.
    #[cfg(test)]
    pub fn GetClipCursor(rect: *mut Rect) -> Bool32;
    // A panel that takes the keyboard asks for the foreground with this. The
    // tests use it too: `ClipCursor` and `SetCursorPos` are restricted to the
    // process that owns the foreground window, and CI has nobody to click on
    // ours. This is the click.
    pub fn SetForegroundWindow(hwnd: Handle) -> Bool32;
    // The other half of that request: `SetForegroundWindow` can be refused,
    // answer success while the foreground lock leaves another process in
    // front, or be honoured and then overtaken, and none of it shows up in
    // anything this backend keeps. A panel asks this afterwards to know whether
    // the foreground is really its own (see `panel::foreground_granted`), and
    // the tests ask it to confirm the foreground they depend on.
    pub fn GetForegroundWindow() -> Handle;
    // The window of this thread holding the keyboard focus, or null. Read once,
    // when a window's accessibility adapter is made: a window shown as it is
    // created takes the focus before the adapter exists to hear it.
    #[cfg(feature = "accesskit")]
    pub fn GetFocus() -> Handle;
    pub fn ClientToScreen(hwnd: Handle, point: *mut Point) -> Bool32;
    pub fn ScreenToClient(hwnd: Handle, point: *mut Point) -> Bool32;
    // The region is in window coordinates, frame included. On success the
    // **system** owns it and frees it when the window goes or a later call
    // replaces it; on failure it stays the caller's. Null removes the region.
    pub fn SetWindowRgn(hwnd: Handle, region: Handle, redraw: Bool32) -> i32;
    // Which kind of device a `WM_POINTER*` message's pointer id belongs to.
    // Answers only while that pointer is live, which is why it is asked inside
    // the window procedure rather than at translation time.
    pub fn GetPointerType(pointer_id: u32, kind: *mut u32) -> Bool32;
    pub fn SetCursorPos(x: i32, y: i32) -> Bool32;
    pub fn GetCursorPos(point: *mut Point) -> Bool32;
    pub fn SetCursor(cursor: Handle) -> Handle;
    // Returns the new display count; the cursor is drawn while it is >= 0,
    // which is why the count has to be balanced rather than merely decremented.
    pub fn ShowCursor(show: Bool32) -> i32;
    pub fn GetKeyboardState(state: *mut u8) -> Bool32;
    pub fn MapVirtualKeyW(code: u32, map_type: u32) -> u32;
    pub fn RegisterRawInputDevices(devices: *const RawInputDevice, count: u32, size: u32)
    -> Bool32;
    pub fn GetRawInputData(
        raw_input: Handle,
        command: u32,
        data: *mut c_void,
        size: *mut u32,
        header_size: u32,
    ) -> u32;
    // With `RIDI_DEVICENAME`, `size` is in **characters**, not bytes, and a
    // null `data` asks for the length the name needs.
    pub fn GetRawInputDeviceInfoW(
        device: Handle,
        command: u32,
        data: *mut c_void,
        size: *mut u32,
    ) -> u32;
    pub fn GetSystemMetrics(index: i32) -> i32;
    // A window's icon sizes at its own DPI; see `window::IconSides`.
    pub fn GetSystemMetricsForDpi(index: i32, dpi: u32) -> i32;
    // The executable's own icon for the window class and each window; see
    // `icon::IconSource`.
    pub fn LoadImageW(
        instance: Handle,
        name: *const u16,
        kind: u32,
        width: i32,
        height: i32,
        flags: u32,
    ) -> Handle;
    pub fn DestroyIcon(icon: Handle) -> Bool32;
    // The clipboard. `OpenClipboard` **fails while another process has it
    // open**, which is routine rather than exceptional, so every one of these
    // is reached through the guard in `win32::clipboard` and never directly.
    // A registered format id is an atom in the window station's table, is the
    // same number for the same name in every process, and is what carries a
    // mime type Windows has no `CF_*` for.
    pub fn RegisterClipboardFormatW(name: *const u16) -> u32;
    pub fn OpenClipboard(hwnd: Handle) -> Bool32;
    pub fn CloseClipboard() -> Bool32;
    pub fn EmptyClipboard() -> Bool32;
    // Ownership of the handle passes to the **system** on success, and stays
    // ours on failure — the asymmetry the guard exists to get right.
    pub fn SetClipboardData(format: u32, mem: Handle) -> Handle;
    // The returned handle belongs to the clipboard: it must not be freed, and
    // it is valid only until `CloseClipboard`.
    pub fn GetClipboardData(format: u32) -> Handle;
    // Test-only: "the clipboard was closed on every path out" is a claim about
    // the *system's* state, not about a field this backend keeps, and this is
    // the only thing that can see it. Null means nobody has it open.
    #[cfg(test)]
    pub fn GetOpenClipboardWindow() -> Handle;
}

// The `shell32` surface: file drops, the appbar a reserving panel is, and
// `ShellExecuteW` for `open_url`.
//
// The fifth system library, on the same terms as `shcore` above — `shell32.dll`
// is present on every Windows this backend can run on, so there is nothing for
// a runtime probe to discover. It is here because `WM_DROPFILES` hands over an
// `HDROP`, which is a shell object rather than a window-manager one: only these
// four calls can read it, and the alternative is parsing the `DROPFILES`
// structure by hand, which means owning the `fWide` ANSI case that shell32
// already owns. See `win32::dnd`.
#[cfg(target_os = "windows")]
#[link(name = "shell32")]
unsafe extern "system" {
    // Sets or clears `WS_EX_ACCEPTFILES`; see `style::EX_ACCEPT_FILES` for why
    // that matters to anything that rewrites the extended style word.
    pub fn DragAcceptFiles(hwnd: Handle, accept: Bool32);
    // Returns a message-specific value; `ABM_NEW` and `ABM_REMOVE` answer
    // `TRUE` on success, and `ABM_QUERYPOS` and `ABM_SETPOS` write `data.rc`.
    pub fn SHAppBarMessage(message: u32, data: *mut AppBarData) -> usize;
    // With `DRAG_QUERY_COUNT` it answers the number of files and writes
    // nothing; with an index and a null buffer it answers the length in
    // characters, excluding the terminator; with an index and a buffer it
    // copies and answers how much it copied.
    pub fn DragQueryFileW(hdrop: Handle, index: u32, buffer: *mut u16, size: u32) -> u32;
    // Where in the window's **client** area the drop happened.
    pub fn DragQueryPoint(hdrop: Handle, point: *mut Point) -> Bool32;
    // Releases the `HDROP`. Not optional: the memory is the shell's and is
    // leaked without it.
    pub fn DragFinish(hdrop: Handle);
    // Answers a pseudo-`HINSTANCE` that is greater than 32 on success and is
    // otherwise the error code. `owner` owns any message box it shows. See
    // `win32::browser`.
    pub fn ShellExecuteW(
        owner: Handle,
        verb: *const u16,
        file: *const u16,
        parameters: *const u16,
        directory: *const u16,
        show: i32,
    ) -> Handle;
}

// The `ole32` surface: entering and leaving a COM apartment around
// `ShellExecuteW`, which may hand the request to a COM handler. On the same
// terms as `shell32`: part of every Windows. See `win32::browser`.
#[cfg(target_os = "windows")]
#[link(name = "ole32")]
unsafe extern "system" {
    // An `HRESULT`: `S_OK` or `S_FALSE` owe a `CoUninitialize` on this
    // thread, `RPC_E_CHANGED_MODE` does not.
    pub fn CoInitializeEx(reserved: *const c_void, flags: u32) -> i32;
    pub fn CoUninitialize();
}

// The `imm32` surface: the input method's composition string, and where its
// windows go. A Text Services Framework IME reaches a window that is not
// TSF-aware through these same calls, so this is the whole surface for both.
#[cfg(target_os = "windows")]
#[link(name = "imm32")]
unsafe extern "system" {
    // Null for a window whose thread has no input context; released with
    // `ImmReleaseContext` by whoever took it.
    pub fn ImmGetContext(hwnd: Handle) -> Handle;
    pub fn ImmReleaseContext(hwnd: Handle, context: Handle) -> Bool32;
    // With a null buffer it answers the size in **bytes**; with a buffer it
    // copies and answers how many bytes it copied. `GCS_CURSORPOS` answers the
    // cursor as a code unit index and copies nothing.
    pub fn ImmGetCompositionStringW(
        context: Handle,
        index: u32,
        buffer: *mut c_void,
        size: u32,
    ) -> i32;
    pub fn ImmSetCompositionWindow(context: Handle, form: *const CompositionForm) -> Bool32;
    pub fn ImmSetCandidateWindow(context: Handle, form: *const CandidateForm) -> Bool32;
    // With a null context and no flags it leaves the window with no input
    // context, which keeps the input method out of it; `IACE_DEFAULT` gives
    // the window back its thread's default context.
    pub fn ImmAssociateContextEx(hwnd: Handle, context: Handle, flags: u32) -> Bool32;
}

// The `dwmapi` surface: one call, for the frame of a transparent window. On
// the same terms as `shcore`: the library is part of every Windows this backend
// runs on. An attribute the running Windows does not know is refused with
// `E_INVALIDARG`, which is a result, not a missing symbol.
#[cfg(target_os = "windows")]
#[link(name = "dwmapi")]
unsafe extern "system" {
    // An `HRESULT`; reads `size` bytes from `value`.
    pub fn DwmSetWindowAttribute(
        hwnd: Handle,
        attribute: u32,
        value: *const c_void,
        size: u32,
    ) -> i32;
}

// The `gdi32` surface: the class background brush, and the regions a window's
// input region is built from.
#[cfg(target_os = "windows")]
#[link(name = "gdi32")]
unsafe extern "system" {
    pub fn GetStockObject(object: i32) -> Handle;
    // Null when the system is out of GDI objects. The far edges are exclusive.
    pub fn CreateRectRgn(left: i32, top: i32, right: i32, bottom: i32) -> Handle;
    // Writes the combination into `destination`, which must already exist,
    // and answers the result's complexity, or `ERROR`.
    pub fn CombineRgn(destination: Handle, first: Handle, second: Handle, mode: i32) -> i32;
    pub fn DeleteObject(object: Handle) -> Bool32;
}

// The `shcore` surface: per-monitor DPI. `GetDpiForMonitor` lives here rather
// than in `user32` because it arrived with Windows 8.1's shell rather than with
// 1607's window manager. It is the per-*monitor* counterpart of
// `GetDpiForWindow`, and it is needed because a `MonitorInfo` has a scale
// factor even when no window of ours is on that monitor.
#[cfg(target_os = "windows")]
#[link(name = "shcore")]
unsafe extern "system" {
    pub fn GetDpiForMonitor(
        monitor: Handle,
        dpi_type: i32,
        dpi_x: *mut u32,
        dpi_y: *mut u32,
    ) -> i32;
}

// The `kernel32` surface.
#[cfg(target_os = "windows")]
#[link(name = "kernel32")]
unsafe extern "system" {
    pub fn GetModuleHandleW(name: *const u16) -> Handle;
    pub fn GetLastError() -> u32;
    // A module's resources, for the icon the window class takes from the
    // executable. The callback runs inside the call, once per name, and
    // returning zero stops the walk.
    pub fn EnumResourceNamesW(
        module: Handle,
        kind: *const u16,
        callback: EnumResNameProc,
        param: Lparam,
    ) -> Bool32;
    #[cfg(test)]
    pub fn LoadLibraryExW(name: *const u16, file: Handle, flags: u32) -> Handle;
    #[cfg(test)]
    pub fn FreeLibrary(module: Handle) -> Bool32;
    // The clipboard's payloads. A `GMEM_MOVEABLE` block has no address until it
    // is locked, and the lock count has to be balanced exactly as
    // `ShowCursor`'s does — an unbalanced one pins a block the system wants to
    // move for as long as the process lives.
    pub fn GlobalAlloc(flags: u32, bytes: usize) -> Handle;
    pub fn GlobalFree(mem: Handle) -> Handle;
    pub fn GlobalLock(mem: Handle) -> *mut c_void;
    pub fn GlobalUnlock(mem: Handle) -> Bool32;
    // May answer **more** than was asked for: the documented contract is that a
    // block is at least the requested size. See `win32::clipboard` for what
    // that means for a payload read back.
    pub fn GlobalSize(mem: Handle) -> usize;
    // Milliseconds since the system started, 64-bit: the clock `MSG::time` is
    // on. See `TimeBase` for why that makes Win32's timestamp rebasing the
    // easiest of the native backends' and still not free.
    pub fn GetTickCount64() -> u64;
    // The high-resolution timer `wait_events` sleeps on, so a short timeout is
    // not rounded up to the next clock tick. `due` is in 100 ns units and
    // negative for "relative to now".
    pub fn CreateWaitableTimerExW(
        attributes: *const c_void,
        name: *const u16,
        flags: u32,
        access: u32,
    ) -> Handle;
    pub fn SetWaitableTimer(
        timer: Handle,
        due: *const i64,
        period: i32,
        completion: *const c_void,
        argument: *const c_void,
        resume: Bool32,
    ) -> Bool32;
    pub fn CloseHandle(handle: Handle) -> Bool32;
    // The doorbell a `ShellWaker` rings from another thread: an auto-reset
    // event in the handle set `wait_events` waits on. See `win32::wake`.
    pub fn CreateEventW(
        attributes: *const c_void,
        manual_reset: Bool32,
        initial_state: Bool32,
        name: *const u16,
    ) -> Handle;
    pub fn SetEvent(event: Handle) -> Bool32;
    // What keeps the display on for `set_idle_inhibit`: the calling thread's
    // execution state, held until it is changed or the thread exits. Answers
    // the state it replaced, or zero for a refusal. See `win32::awake`.
    pub fn SetThreadExecutionState(flags: u32) -> u32;
}

// ---------------------------------------------------------------------------
// Small helpers over the imports
// ---------------------------------------------------------------------------

/// A Rust string as a NUL-terminated UTF-16 buffer, or `None` if it contains an
/// interior NUL.
///
/// Every `*W` entry point takes a NUL-terminated string, so an interior NUL
/// silently truncates rather than failing — a window titled `"save\0nothing"`
/// would appear as `"save"` in the taskbar with no error anywhere. The two
/// Linux backends reject the same input for the same reason, so the seam gives
/// one answer on every platform.
pub fn wide(text: &str) -> Option<Vec<u16>> {
    if text.as_bytes().contains(&0) {
        return None;
    }
    let mut buffer: Vec<u16> = text.encode_utf16().collect();
    buffer.push(0);
    Some(buffer)
}

/// `CLOCK`-equivalent: system uptime in nanoseconds.
///
/// `GetTickCount64` rather than `QueryPerformanceCounter`, and deliberately:
/// [`Msg::time`] is a `GetTickCount` value, so this is the clock the events
/// this backend has to rebase are already on. Reading a *different*, higher
/// resolution clock and subtracting a tick count from it would introduce an
/// error of up to one tick period (about 15.6 ms by default) into every
/// timestamp, in exchange for precision the source data does not have.
#[cfg(target_os = "windows")]
pub fn tick_nanos() -> u64 {
    // SAFETY: `GetTickCount64` takes no arguments, reads no memory and cannot
    // fail; it is available on every Windows this backend supports.
    unsafe { GetTickCount64() }.saturating_mul(1_000_000)
}
