//! Win32 constants, message IDs, window styles, DWM attributes, and virtual
//! key codes.

/// Window and extended window styles.
pub mod style {
    /// `WS_POPUP` — no frame, no caption. Borderless is this bit and the
    /// absence of the others.
    pub const POPUP: u32 = 0x8000_0000;
    /// `WS_VISIBLE`.
    pub const VISIBLE: u32 = 0x1000_0000;
    /// `WS_CLIPSIBLINGS`.
    pub const CLIP_SIBLINGS: u32 = 0x0400_0000;
    /// `WS_CLIPCHILDREN`.
    pub const CLIP_CHILDREN: u32 = 0x0200_0000;
    /// `WS_CAPTION` — the title bar, and `WS_BORDER | WS_DLGFRAME`.
    pub const CAPTION: u32 = 0x00C0_0000;
    /// `WS_SYSMENU` — the system menu, and therefore the close button.
    pub const SYS_MENU: u32 = 0x0008_0000;
    /// `WS_THICKFRAME` — the resize border.
    pub const THICK_FRAME: u32 = 0x0004_0000;
    /// `WS_MINIMIZEBOX`.
    pub const MINIMIZE_BOX: u32 = 0x0002_0000;
    /// `WS_MAXIMIZEBOX`.
    pub const MAXIMIZE_BOX: u32 = 0x0001_0000;
    /// `WS_OVERLAPPEDWINDOW`.
    pub const OVERLAPPED_WINDOW: u32 =
        CAPTION | SYS_MENU | THICK_FRAME | MINIMIZE_BOX | MAXIMIZE_BOX;

    /// `WS_EX_APPWINDOW` — force a taskbar button.
    pub const EX_APP_WINDOW: u32 = 0x0004_0000;
    /// `WS_EX_WINDOWEDGE`.
    pub const EX_WINDOW_EDGE: u32 = 0x0000_0100;
    /// `WS_EX_TOOLWINDOW` — no taskbar button and no place in Alt-Tab: what
    /// a panel is.
    pub const EX_TOOL_WINDOW: u32 = 0x0000_0080;
    /// `WS_EX_TOPMOST` — above every window without it.
    pub const EX_TOPMOST: u32 = 0x0000_0008;
    /// `WS_EX_NOACTIVATE` — a click does not make the window the foreground
    /// one, so the keyboard stays where it was. Mouse messages still arrive.
    pub const EX_NO_ACTIVATE: u32 = 0x0800_0000;
    /// `WS_EX_NOREDIRECTIONBITMAP` — DWM keeps no redirection surface for the
    /// window, so it shows only what DirectComposition gives it: what a
    /// transparent window is. Fixed at creation; a style rewrite carries it
    /// across rather than trying to change it.
    pub const EX_NO_REDIRECTION_BITMAP: u32 = 0x0020_0000;
    /// `WS_EX_ACCEPTFILES` — **what `DragAcceptFiles` sets**, and therefore
    /// state rather than style.
    ///
    /// Documented as the extended style that call toggles, which is the whole
    /// reason it is named here: a mode change rewrites the extended style word
    /// from [`geometry::styles`](super::super::super::geometry::styles), and a rewrite
    /// that does not carry this bit across silently stops a window receiving
    /// `WM_DROPFILES`. Exactly the hazard `WS_VISIBLE` has, one word over.
    pub const EX_ACCEPT_FILES: u32 = 0x0000_0010;
}

/// `DwmSetWindowAttribute`'s attributes and values, for the frame a
/// transparent window is given.
pub mod dwm {
    /// `DWMWA_WINDOW_CORNER_PREFERENCE`: whether DWM rounds the window's
    /// corners. Windows 11 and later; earlier versions refuse the attribute and
    /// never round.
    pub const WINDOW_CORNER_PREFERENCE: u32 = 33;
    /// `DWMWCP_DEFAULT`: the system decides.
    pub const CORNER_DEFAULT: u32 = 0;
    /// `DWMWCP_DONOTROUND`: square corners.
    pub const CORNER_DO_NOT_ROUND: u32 = 1;
    /// `DWMWA_BORDER_COLOR`: the colour of the border DWM draws around the
    /// window. Windows 11 and later, like the corner preference.
    pub const BORDER_COLOR: u32 = 34;
    /// `DWMWA_COLOR_DEFAULT`: the system's border.
    pub const COLOR_DEFAULT: u32 = 0xFFFF_FFFF;
    /// `DWMWA_COLOR_NONE`: no border at all.
    pub const COLOR_NONE: u32 = 0xFFFF_FFFE;
}

/// `SHAppBarMessage`'s messages, edges and notifications.
pub mod appbar {
    /// `ABM_NEW`: registers an appbar and its callback message.
    pub const NEW: u32 = 0x0000_0000;
    /// `ABM_REMOVE`: gives the appbar's space back.
    pub const REMOVE: u32 = 0x0000_0001;
    /// `ABM_QUERYPOS`: asks where a proposed rectangle may go, which moves it
    /// clear of the taskbar and every other appbar on that edge.
    pub const QUERY_POS: u32 = 0x0000_0002;
    /// `ABM_SETPOS`: reserves the rectangle.
    pub const SET_POS: u32 = 0x0000_0003;
    /// `ABM_ACTIVATE`: the appbar was activated or deactivated.
    pub const ACTIVATE: u32 = 0x0000_0006;
    /// `ABM_WINDOWPOSCHANGED`: the appbar's window moved.
    pub const WINDOW_POS_CHANGED: u32 = 0x0000_0009;

    /// `ABE_LEFT`.
    pub const EDGE_LEFT: u32 = 0;
    /// `ABE_TOP`.
    pub const EDGE_TOP: u32 = 1;
    /// `ABE_RIGHT`.
    pub const EDGE_RIGHT: u32 = 2;
    /// `ABE_BOTTOM`.
    pub const EDGE_BOTTOM: u32 = 3;

    /// `ABN_POSCHANGED`: the taskbar or another appbar moved, so this one has
    /// to ask for its place again.
    pub const POS_CHANGED: u32 = 0x0000_0001;
    /// `ABN_FULLSCREENAPP`: a full-screen window opened on this appbar's
    /// monitor (`lParam` nonzero) or the last one closed (zero).
    pub const FULL_SCREEN_APP: u32 = 0x0000_0002;
}

/// The messages the window procedure recognizes.
pub mod msg {
    /// `WM_DESTROY`.
    pub const DESTROY: u32 = 0x0002;
    /// `WM_MOVE` — the window moved, so a pointer clip built from its client
    /// rectangle is now in the wrong place.
    pub const MOVE: u32 = 0x0003;
    /// `WM_SIZE`.
    pub const SIZE: u32 = 0x0005;
    /// `WM_ACTIVATE` — a window of this thread was activated or deactivated.
    pub const ACTIVATE: u32 = 0x0006;
    /// `WM_SETFOCUS`.
    pub const SET_FOCUS: u32 = 0x0007;
    /// `WM_KILLFOCUS`.
    pub const KILL_FOCUS: u32 = 0x0008;
    /// `WM_CLOSE`.
    pub const CLOSE: u32 = 0x0010;
    /// `WM_ACTIVATEAPP` — the foreground moved to or from another process.
    pub const ACTIVATE_APP: u32 = 0x001C;
    /// `WM_SETCURSOR` — asked on every pointer movement over the window, and
    /// the **only** place a cursor shape may be set.
    pub const SET_CURSOR: u32 = 0x0020;
    /// `WM_NCHITTEST` — which part of the window a point is over, and whether
    /// the window is there at all for the pointer.
    pub const NC_HIT_TEST: u32 = 0x0084;
    /// `WM_GETMINMAXINFO`.
    pub const GET_MIN_MAX_INFO: u32 = 0x0024;
    /// `WM_GETOBJECT` — an accessibility client asking for the window's
    /// provider. `lParam` names which object; see `access`. Behind the
    /// feature, because without an adapter nothing answers it.
    #[cfg(feature = "accesskit")]
    pub const GET_OBJECT: u32 = 0x003D;
    /// `WM_DISPLAYCHANGE`.
    pub const DISPLAY_CHANGE: u32 = 0x007E;
    /// `WM_GETICON` — which icon a window shows in one of the
    /// [`ICON_BIG`](super::ICON_BIG) and
    /// [`ICON_SMALL`](super::ICON_SMALL) slots. Test-only: the backend
    /// keeps the icons it sets and never asks.
    #[cfg(test)]
    pub const GET_ICON: u32 = 0x007F;
    /// `WM_SETICON` — gives a window its own icon in one slot, over its
    /// class's. `lParam` is the icon, which stays the sender's to destroy.
    pub const SET_ICON: u32 = 0x0080;
    /// `WM_WINDOWPOSCHANGED` — the window's size, position or place in the
    /// z-order changed. The default handler is what sends `WM_SIZE` and
    /// `WM_MOVE` from it.
    pub const WINDOW_POS_CHANGED: u32 = 0x0047;
    /// `WM_SETTINGCHANGE` — a system parameter changed. With
    /// [`SPI_SET_WORK_AREA`](super::SPI_SET_WORK_AREA) it is a monitor's
    /// work area moving: the taskbar, or an appbar coming or going.
    pub const SETTING_CHANGE: u32 = 0x001A;
    /// `WM_APP + 1`: what this backend registers appbars with, so the shell's
    /// `ABN_*` notifications arrive as this message, with the notification in
    /// `wParam`.
    pub const APP_BAR: u32 = 0x8001;
    /// `WM_NCCREATE`.
    pub const NC_CREATE: u32 = 0x0081;
    /// `WM_NCDESTROY`.
    pub const NC_DESTROY: u32 = 0x0082;
    /// `WM_INPUT_DEVICE_CHANGE` — a raw input device arrived or left. `lParam`
    /// is its handle, `wParam` says which.
    pub const INPUT_DEVICE_CHANGE: u32 = 0x00FE;
    /// `WM_INPUT` — a raw input report.
    pub const INPUT: u32 = 0x00FF;
    /// `WM_KEYDOWN`.
    pub const KEY_DOWN: u32 = 0x0100;
    /// `WM_KEYUP`.
    pub const KEY_UP: u32 = 0x0101;
    /// `WM_CHAR` — one UTF-16 code unit of committed text.
    pub const CHAR: u32 = 0x0102;
    /// `WM_SYSKEYDOWN` — a key pressed with Alt held, or F10.
    pub const SYS_KEY_DOWN: u32 = 0x0104;
    /// `WM_SYSKEYUP`.
    pub const SYS_KEY_UP: u32 = 0x0105;
    /// `WM_IME_STARTCOMPOSITION` — an input method began composing.
    pub const IME_START_COMPOSITION: u32 = 0x010D;
    /// `WM_IME_ENDCOMPOSITION` — the composition was committed or abandoned.
    pub const IME_END_COMPOSITION: u32 = 0x010E;
    /// `WM_IME_COMPOSITION` — the composition changed. `lParam` holds the
    /// `GCS_*` flags naming what did.
    pub const IME_COMPOSITION: u32 = 0x010F;
    /// `WM_IME_SETCONTEXT` — the window is gaining or losing the active input
    /// context. `lParam` holds the `ISC_*` flags saying which of the input
    /// method's own windows the default handler should show.
    pub const IME_SET_CONTEXT: u32 = 0x0281;
    /// `WM_SYSCOMMAND` — a window-menu command. `wParam`'s low four bits are
    /// the system's own and are masked off before comparing with an `SC_*`.
    pub const SYS_COMMAND: u32 = 0x0112;
    /// `WM_MOUSEMOVE`.
    pub const MOUSE_MOVE: u32 = 0x0200;
    /// `WM_LBUTTONDOWN`.
    pub const L_BUTTON_DOWN: u32 = 0x0201;
    /// `WM_LBUTTONUP`.
    pub const L_BUTTON_UP: u32 = 0x0202;
    /// `WM_RBUTTONDOWN`.
    pub const R_BUTTON_DOWN: u32 = 0x0204;
    /// `WM_RBUTTONUP`.
    pub const R_BUTTON_UP: u32 = 0x0205;
    /// `WM_MBUTTONDOWN`.
    pub const M_BUTTON_DOWN: u32 = 0x0207;
    /// `WM_MBUTTONUP`.
    pub const M_BUTTON_UP: u32 = 0x0208;
    /// `WM_MOUSEWHEEL`.
    pub const MOUSE_WHEEL: u32 = 0x020A;
    /// `WM_XBUTTONDOWN` — the two thumb buttons, told apart by `wParam`.
    pub const X_BUTTON_DOWN: u32 = 0x020B;
    /// `WM_XBUTTONUP`.
    pub const X_BUTTON_UP: u32 = 0x020C;
    /// `WM_MOUSEHWHEEL` — the tilt wheel.
    pub const MOUSE_H_WHEEL: u32 = 0x020E;
    /// `WM_POINTERUPDATE` — a pointer moved or changed state. `wParam`'s low
    /// word is the pointer id and its high word the `POINTER_MESSAGE_FLAG_*`
    /// bits; `lParam` is the position in **screen** coordinates.
    pub const POINTER_UPDATE: u32 = 0x0245;
    /// `WM_POINTERDOWN` — a pointer made contact.
    pub const POINTER_DOWN: u32 = 0x0246;
    /// `WM_POINTERUP` — a pointer broke contact.
    pub const POINTER_UP: u32 = 0x0247;
    /// `WM_POINTERCAPTURECHANGED` — the window lost the pointer's capture, so
    /// the rest of its gesture will not arrive here.
    pub const POINTER_CAPTURE_CHANGED: u32 = 0x024C;
    /// `WM_SIZING`.
    pub const SIZING: u32 = 0x0214;
    /// `WM_CAPTURECHANGED` — somebody else took the mouse capture, so ours is
    /// gone whether we released it or not.
    pub const CAPTURE_CHANGED: u32 = 0x0215;
    /// `WM_DROPFILES` — files were dropped on a window that asked for them with
    /// `DragAcceptFiles`. `wParam` is an `HDROP`; see [`dnd`](super::super::super::dnd).
    pub const DROP_FILES: u32 = 0x0233;
    /// `WM_EXITSIZEMOVE` — the modal drag loop finished.
    pub const EXIT_SIZE_MOVE: u32 = 0x0232;
    /// `WM_MOUSELEAVE` — the one-shot `TrackMouseEvent` armed for.
    pub const MOUSE_LEAVE: u32 = 0x02A3;
    /// `WM_DPICHANGED`.
    pub const DPI_CHANGED: u32 = 0x02E0;
}

/// `SIZE_MINIMIZED`, the `wParam` of a `WM_SIZE` that means "iconified".
pub const SIZE_MINIMIZED: usize = 1;

/// `GWL_STYLE`.
pub const GWL_STYLE: i32 = -16;
/// `GWL_EXSTYLE`.
pub const GWL_EX_STYLE: i32 = -20;
/// `GWLP_USERDATA` — where the window procedure finds this shell's shared
/// state. See the `proc` module.
pub const GWLP_USERDATA: i32 = -21;

/// `SW_HIDE`.
pub const SW_HIDE: i32 = 0;
/// `SW_SHOWNORMAL`.
pub const SW_SHOW_NORMAL: i32 = 1;
/// `SW_SHOWNOACTIVATE` — shown at its last size and position, and not
/// activated: how a panel that takes no keyboard is shown.
pub const SW_SHOW_NO_ACTIVATE: i32 = 4;
/// `SW_MINIMIZE`: `ShowWindow` command that iconifies the window.
///
/// Test-only, like [`PM_NOREMOVE`]: the backend never minimizes a window,
/// and the clip test restores it again with [`SW_RESTORE`].
#[cfg(test)]
pub const SW_MINIMIZE: i32 = 6;
/// `SW_RESTORE`: `ShowWindow` command that un-iconifies and activates.
///
/// Test-only; see [`SW_MINIMIZE`].
#[cfg(test)]
pub const SW_RESTORE: i32 = 9;

/// `SWP_NOSIZE`.
pub const SWP_NO_SIZE: u32 = 0x0001;
/// `SWP_NOMOVE`.
pub const SWP_NO_MOVE: u32 = 0x0002;
/// `SWP_NOZORDER`.
pub const SWP_NO_Z_ORDER: u32 = 0x0004;
/// `SWP_NOACTIVATE`.
pub const SWP_NO_ACTIVATE: u32 = 0x0010;
/// `SWP_FRAMECHANGED` — **required** after a style change, or the system
/// keeps drawing the old frame until something else forces a recalculation.
pub const SWP_FRAME_CHANGED: u32 = 0x0020;
/// `SWP_NOOWNERZORDER`.
pub const SWP_NO_OWNER_Z_ORDER: u32 = 0x0200;
/// `HWND_BOTTOM`, as `SetWindowPos`'s insert-after: the bottom of the
/// z-order.
pub const HWND_BOTTOM: isize = 1;
/// `HWND_TOPMOST`, as `SetWindowPos`'s insert-after: the top of the
/// topmost band, which the window joins.
pub const HWND_TOPMOST: isize = -1;

/// `PM_REMOVE`.
pub const PM_REMOVE: u32 = 0x0001;

/// `PM_NOREMOVE` — read the message at the head of the queue and leave it
/// there.
///
/// Test-only, and `#[cfg(test)]` rather than merely unused: the backend
/// itself always drains with [`PM_REMOVE`], and the one caller is the
/// diagnostic peek that explains a wait which came back before its timeout.
/// A `QS_*` word says what *kind* of message is in the queue; this is how a
/// test gets the id, the window and the parameters of the actual one.
#[cfg(test)]
pub const PM_NOREMOVE: u32 = 0x0000;

/// `MONITORINFOF_PRIMARY`.
pub const MONITOR_PRIMARY: u32 = 0x0000_0001;
/// `MONITOR_DEFAULTTONEAREST`.
pub const MONITOR_DEFAULT_TO_NEAREST: u32 = 0x0000_0002;

/// `HTTRANSPARENT`, as `WM_NCHITTEST`'s answer: the window is not there
/// for the pointer, which goes to the window beneath it on this thread.
pub const HT_TRANSPARENT: isize = -1;

/// `SPI_SETWORKAREA`, as `WM_SETTINGCHANGE`'s `wParam`.
pub const SPI_SET_WORK_AREA: usize = 0x002F;

/// `MDT_EFFECTIVE_DPI` — the scale the *user* chose, which is the one every
/// other window on the desktop is laid out at.
pub const MDT_EFFECTIVE_DPI: i32 = 0;

/// `ENUM_CURRENT_SETTINGS`.
pub const ENUM_CURRENT_SETTINGS: u32 = 0xFFFF_FFFF;

/// `QDC_ONLY_ACTIVE_PATHS` — `QueryDisplayConfig` flags: only the paths
/// currently driving a display.
pub const QDC_ONLY_ACTIVE_PATHS: u32 = 0x0000_0002;
/// `DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME` — the
/// `DisplayConfigGetDeviceInfo` request that names a path's source.
pub const DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME: i32 = 1;
/// `DISPLAYCONFIG_MODE_INFO_TYPE_TARGET` — a mode array entry describing a
/// target (a display) rather than a source.
pub const DISPLAYCONFIG_MODE_INFO_TYPE_TARGET: i32 = 2;
/// `DISPLAYCONFIG_PATH_TARGET_MODE_IDX_INVALID` — the "no mode" sentinel in
/// the high 16 bits of `DisplayConfigPathTargetInfo::mode_info_idx`.
pub const DISPLAYCONFIG_PATH_TARGET_MODE_IDX_INVALID: u32 = 0xffff;
/// `ERROR_SUCCESS` — the LONG success code every `LONG`-returning call here
/// reports.
pub const ERROR_SUCCESS: i32 = 0;

/// `DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2`, which is a pseudo-handle
/// rather than an enumerator.
pub const DPI_PER_MONITOR_AWARE_V2: isize = -4;

/// `USER_DEFAULT_SCREEN_DPI` — the DPI that is 100%.
pub const DEFAULT_DPI: u32 = 96;

/// `CW_USEDEFAULT` — "you choose", for a position with no monitor to
/// place against.
///
/// The literal is `0x80000000` as a **signed** `int`, which is
/// `i32::MIN` — not a large positive number, and a window placed at a
/// large positive number is off the desktop.
pub const CW_USE_DEFAULT: i32 = i32::MIN;

/// `IDC_ARROW`, as the integer resource id `MAKEINTRESOURCE` wraps.
pub const IDC_ARROW: usize = 32_512;
/// `IDC_IBEAM`.
pub const IDC_IBEAM: usize = 32_513;
/// `IDC_WAIT`.
pub const IDC_WAIT: usize = 32_514;
/// `IDC_CROSS`.
pub const IDC_CROSS: usize = 32_515;
/// `IDC_SIZENWSE`.
pub const IDC_SIZE_NWSE: usize = 32_642;
/// `IDC_SIZENESW`.
pub const IDC_SIZE_NESW: usize = 32_643;
/// `IDC_SIZEWE`.
pub const IDC_SIZE_WE: usize = 32_644;
/// `IDC_SIZENS`.
pub const IDC_SIZE_NS: usize = 32_645;
/// `IDC_SIZEALL`.
pub const IDC_SIZE_ALL: usize = 32_646;
/// `IDC_NO`.
pub const IDC_NO: usize = 32_648;
/// `IDC_HAND`.
pub const IDC_HAND: usize = 32_649;
/// `IDC_APPSTARTING`.
pub const IDC_APP_STARTING: usize = 32_650;

/// `BLACK_BRUSH`.
pub const BLACK_BRUSH: i32 = 4;
/// `RGN_OR` — `CombineRgn` makes the union of its two sources.
pub const RGN_OR: i32 = 2;
/// `ERROR` — what `CombineRgn` answers when it could not combine.
pub const REGION_ERROR: i32 = 0;
/// `CS_HREDRAW | CS_VREDRAW` — repaint the whole client area on a resize,
/// so a window being dragged wider does not show stale pixels in the strip
/// that just appeared.
pub const CS_REDRAW: u32 = 0x0002 | 0x0001;

/// `ERROR_ACCESS_DENIED` — what `SetProcessDpiAwarenessContext`
/// reports when the awareness was already set, by a manifest or by an
/// earlier call.
pub const ERROR_ACCESS_DENIED: u32 = 5;
/// `ERROR_CLASS_ALREADY_EXISTS`.
pub const ERROR_CLASS_ALREADY_EXISTS: u32 = 1410;

/// `QS_ALLINPUT` — every kind of message, `QS_SENDMESSAGE` included.
///
/// **Not what the wait asks for**; see [`QS_ALL_EVENTS`]. This is what
/// `GetQueueStatus` is asked for when a test has to explain a wait that came
/// back early, because reporting *everything* is what makes the diagnosis
/// complete — and it is the bit this constant has and the other one does not
/// that ended a three-round-trip investigation.
///
/// `MWMO_INPUTAVAILABLE` is deliberately **not** declared beside it: the
/// shell's `wait` drains the queue itself and then sleeps with no flags,
/// which is the stronger form of what that flag was there for. The CI
/// evidence that took it out is written up on that function.
///
/// Test-only since the wait moved to [`QS_ALL_EVENTS`], on the same terms as
/// [`Rect::intersect`](super::Rect::intersect): the backend never asks for
/// this mask, and only a test has to *explain* a wake.
#[cfg(test)]
pub const QS_ALL_INPUT: u32 = 0x04FF;
/// `QS_ALLEVENTS` — `QS_ALLINPUT` **minus `QS_SENDMESSAGE`**, and what
/// [`wait`](crate::win32::Win32Shell) actually sleeps on.
///
/// # The one bit that cannot be drained
///
/// A message *sent* to a window of this thread — `SendMessageW` from another
/// process, and the system does this constantly — sets `QS_SENDMESSAGE`.
/// `PeekMessageW` **processes** such a message but never *returns* it, so it
/// can neither report it nor clear its bit: the instrumented CI run that
/// settled this reported `GetQueueStatus` = `0x400040` with `PeekMessageW`
/// (`PM_NOREMOVE`) answering `None` in the same breath. MSDN says as much in
/// its own caveat — the presence of a `QS_` flag does not guarantee that a
/// subsequent `PeekMessage` will return a message. So a wait that includes
/// `QS_SENDMESSAGE` returns immediately, every time, and no amount of
/// draining fixes it because there is nothing retrievable to drain.
///
/// # What it costs, stated rather than glossed
///
/// A sent message that arrives *while* this thread is asleep no longer wakes
/// it; it waits out the timeout and is dispatched by the next
/// `drain_messages`. That is the trade this constant makes, and it is the
/// reason `SendMessageTimeout` exists — a well-behaved broadcaster does not
/// rely on the recipient being awake.
pub const QS_ALL_EVENTS: u32 = 0x04BF;
/// `INFINITE`.
pub const INFINITE: u32 = 0xFFFF_FFFF;
/// `WAIT_OBJECT_0` — the first handle was signalled, or, with a handle
/// count of zero, a message is available. With `n` handles a message is
/// `WAIT_OBJECT_0 + n`.
pub const WAIT_OBJECT_0: u32 = 0;
/// `CREATE_WAITABLE_TIMER_HIGH_RESOLUTION` — a timer that fires to the
/// hundred-nanosecond due time rather than on the next system clock tick.
/// Windows 10 1803 and later; refused as an invalid parameter before that.
pub const CREATE_WAITABLE_TIMER_HIGH_RESOLUTION: u32 = 0x0000_0002;
/// `TIMER_MODIFY_STATE | SYNCHRONIZE` — enough to set a timer and wait on it.
pub const TIMER_SET_AND_WAIT: u32 = 0x0000_0002 | 0x0010_0000;
/// `WAIT_TIMEOUT` — the wait slept for its whole timeout, which is the
/// outcome [`ShellCaps::EVENT_WAIT`](crate::ShellCaps::EVENT_WAIT) claims is
/// reachable.
pub const WAIT_TIMEOUT: u32 = 258;
/// `WAIT_FAILED`. `GetLastError` says why, and a wait that fails returns
/// *immediately* — which is indistinguishable from a wait that woke, unless
/// the return value is read.
pub const WAIT_FAILED: u32 = 0xFFFF_FFFF;

/// `ES_SYSTEM_REQUIRED` — the system does not sleep while it is held.
pub const ES_SYSTEM_REQUIRED: u32 = 0x0000_0001;
/// `ES_DISPLAY_REQUIRED` — the display stays on, and with it the
/// screensaver stays off, while it is held.
pub const ES_DISPLAY_REQUIRED: u32 = 0x0000_0002;
/// `ES_CONTINUOUS` — the other flags passed with it hold until the next
/// call, rather than resetting the idle timer once. Passed alone, it ends
/// whatever the thread held.
pub const ES_CONTINUOUS: u32 = 0x8000_0000;

/// `COINIT_APARTMENTTHREADED` — the single-threaded apartment, which is
/// what `ShellExecuteW`'s documentation asks its caller to be in.
pub const COINIT_APARTMENT_THREADED: u32 = 0x2;
/// `COINIT_DISABLE_OLE1DDE` — no OLE 1 DDE window, as the same
/// documentation asks.
pub const COINIT_DISABLE_OLE1DDE: u32 = 0x4;
/// `S_OK` from `CoInitializeEx`: this call made the apartment.
pub const S_OK: i32 = 0;
/// `S_FALSE` from `CoInitializeEx`: the thread was already in a
/// single-threaded apartment. Still owes a `CoUninitialize`.
pub const S_FALSE: i32 = 1;
/// `RPC_E_CHANGED_MODE` — the thread is already in the multithreaded
/// apartment. Nothing was initialized and nothing is owed.
pub const RPC_E_CHANGED_MODE: i32 = 0x8001_0106_u32.cast_signed();

/// `HTCLIENT` — the `WM_SETCURSOR` hit-test code for the drawable area.
///
/// Every other value is a piece of the frame the *system* owns a cursor
/// for: the resize arrows on a border, the arrow over the caption. Setting
/// ours for those would replace a working resize affordance with an arrow.
pub const HT_CLIENT: u32 = 1;

/// `TME_LEAVE`.
pub const TME_LEAVE: u32 = 0x0000_0002;

/// `SC_KEYMENU` — the `WM_SYSCOMMAND` that opens the window menu from the
/// keyboard.
pub const SC_KEY_MENU: usize = 0xF100;
/// The bits of a `WM_SYSCOMMAND`'s `wParam` that name the command; the low
/// four are the system's own.
pub const SC_COMMAND_MASK: usize = 0xFFF0;

/// `XBUTTON1` — the `wParam` high word of a `WM_XBUTTON*`, "back".
pub const XBUTTON1: u32 = 0x0001;
/// `XBUTTON2` — "forward".
pub const XBUTTON2: u32 = 0x0002;

/// `WHEEL_DELTA` — one detent of a notched wheel.
///
/// A high-resolution wheel reports fractions of it, which is why the
/// division that produces
/// [`ScrollDelta::Lines`](crcbl_core::input::ScrollDelta::Lines) is done in
/// floating point rather than as an integer count of detents.
///
/// `i16` because that is the width the message carries it in, and because
/// it converts to `f32` losslessly — a widening cast on the divisor is the
/// kind of thing that goes unnoticed until a lint changes.
pub const WHEEL_DELTA: i16 = 120;

/// `PT_TOUCH` — the `POINTER_INPUT_TYPE` `GetPointerType` answers for a
/// finger. Pen, touchpad and mouse pointers have their own values and are
/// left to the legacy mouse messages `DefWindowProc` synthesizes from them.
pub const PT_TOUCH: u32 = 2;
/// `POINTER_MESSAGE_FLAG_INCONTACT`, in the high word of a pointer
/// message's `wParam`.
pub const POINTER_MESSAGE_FLAG_IN_CONTACT: u32 = 0x0004;
/// `POINTER_MESSAGE_FLAG_PRIMARY` — the first contact of the interaction,
/// the only one the system turns into mouse messages.
pub const POINTER_MESSAGE_FLAG_PRIMARY: u32 = 0x2000;
/// `POINTER_MESSAGE_FLAG_CANCELED` — the system took the gesture away, so
/// this `WM_POINTERUP` is not a completed touch.
pub const POINTER_MESSAGE_FLAG_CANCELED: u32 = 0x8000;

/// `HID_USAGE_PAGE_GENERIC`.
pub const HID_USAGE_PAGE_GENERIC: u16 = 0x01;
/// `HID_USAGE_GENERIC_MOUSE`.
pub const HID_USAGE_GENERIC_MOUSE: u16 = 0x02;
/// `HID_USAGE_GENERIC_KEYBOARD`.
pub const HID_USAGE_GENERIC_KEYBOARD: u16 = 0x06;
/// `RIDEV_DEVNOTIFY` — deliver `WM_INPUT_DEVICE_CHANGE` when a device of
/// this usage arrives or leaves.
pub const RIDEV_DEV_NOTIFY: u32 = 0x0000_2000;
/// `RID_INPUT` — ask `GetRawInputData` for the report rather than its
/// header.
pub const RID_INPUT: u32 = 0x1000_0003;
/// `RIDI_DEVICENAME` — ask `GetRawInputDeviceInfoW` for the device's
/// interface path, which outlives the handle across a replug.
pub const RIDI_DEVICE_NAME: u32 = 0x2000_0007;
/// `RIM_TYPEMOUSE`.
pub const RIM_TYPE_MOUSE: u32 = 0;
/// `RIM_TYPEKEYBOARD`.
pub const RIM_TYPE_KEYBOARD: u32 = 1;
/// `RI_KEY_BREAK` — the report is a release.
pub const RI_KEY_BREAK: u16 = 0x0001;
/// `RI_KEY_E0` — the scan code carries the `E0` prefix.
pub const RI_KEY_E0: u16 = 0x0002;
/// `RI_KEY_E1` — the scan code carries the `E1` prefix (Pause alone).
pub const RI_KEY_E1: u16 = 0x0004;
/// `RI_MOUSE_LEFT_BUTTON_DOWN`; each button's up edge is the next bit.
pub const RI_MOUSE_LEFT_BUTTON_DOWN: u16 = 0x0001;
/// `RI_MOUSE_RIGHT_BUTTON_DOWN`.
pub const RI_MOUSE_RIGHT_BUTTON_DOWN: u16 = 0x0004;
/// `RI_MOUSE_MIDDLE_BUTTON_DOWN`.
pub const RI_MOUSE_MIDDLE_BUTTON_DOWN: u16 = 0x0010;
/// `RI_MOUSE_BUTTON_4_DOWN` — `XBUTTON1`, "back".
pub const RI_MOUSE_BUTTON_4_DOWN: u16 = 0x0040;
/// `RI_MOUSE_BUTTON_5_DOWN` — `XBUTTON2`, "forward".
pub const RI_MOUSE_BUTTON_5_DOWN: u16 = 0x0100;
/// `RI_MOUSE_WHEEL`.
pub const RI_MOUSE_WHEEL: u16 = 0x0400;
/// `RI_MOUSE_HWHEEL`.
pub const RI_MOUSE_H_WHEEL: u16 = 0x0800;
/// `GIDC_REMOVAL` — the `wParam` of a `WM_INPUT_DEVICE_CHANGE` for a device
/// that left.
pub const GIDC_REMOVAL: usize = 2;

/// `GCS_COMPSTR` — the composition string changed, or the index that reads
/// it.
pub const GCS_COMP_STR: u32 = 0x0008;
/// `ISC_SHOWUICOMPOSITIONWINDOW` — in `WM_IME_SETCONTEXT`'s `lParam`, asks
/// the default handler to show the input method's own composition window.
pub const ISC_SHOW_UI_COMPOSITION_WINDOW: u32 = 0x8000_0000;
/// `GCS_CURSORPOS` — the index that reads the cursor within it.
pub const GCS_CURSOR_POS: u32 = 0x0080;
/// `GCS_RESULTSTR` — the composition produced a result, or the index that
/// reads it.
pub const GCS_RESULT_STR: u32 = 0x0800;
/// `IACE_DEFAULT` — give a window back its default input context.
pub const IACE_DEFAULT: u32 = 0x0010;
/// `CFS_DEFAULT` — the input method places its window itself.
pub const CFS_DEFAULT: u32 = 0x0000;
/// `CFS_POINT` — the composition window starts at `ptCurrentPos`.
pub const CFS_POINT: u32 = 0x0002;
/// `CFS_EXCLUDE` — the candidate list opens at `ptCurrentPos` without
/// covering `rcArea`.
pub const CFS_EXCLUDE: u32 = 0x0080;
/// `MOUSE_MOVE_ABSOLUTE` — the report carries a *position*, not a delta.
///
/// Set by a remote-desktop session, a tablet and some virtual machines. A
/// backend that assumes relative motion reads a screen coordinate as a
/// delta, which sends the camera to the far wall on the first event.
pub const MOUSE_MOVE_ABSOLUTE: u16 = 0x0001;
/// `MOUSE_VIRTUAL_DESKTOP` — an absolute report normalized over the whole
/// virtual desktop rather than over the primary monitor.
pub const MOUSE_VIRTUAL_DESKTOP: u16 = 0x0002;
/// The range an absolute [`RawMouse`](super::RawMouse) coordinate is
/// normalized to.
pub const ABSOLUTE_RANGE: i32 = 65_535;

/// `SM_CXSCREEN`.
pub const SM_CX_SCREEN: i32 = 0;
/// `SM_CYSCREEN`.
pub const SM_CY_SCREEN: i32 = 1;
/// `SM_XVIRTUALSCREEN` — the virtual screen's left edge, which is
/// **negative** whenever a secondary monitor sits to the left of the
/// primary. A virtual screen assumed to start at the origin is the reason a
/// multi-monitor rectangle test passes on one desk and fails on another.
///
/// Test-only, with the two extents below it: the backend never needs the
/// desktop's origin, because `ClipCursor` clamps to it without being asked.
/// A test that has to predict the clamp does.
#[cfg(test)]
pub const SM_X_VIRTUAL_SCREEN: i32 = 76;
/// `SM_YVIRTUALSCREEN`. See [`SM_X_VIRTUAL_SCREEN`].
#[cfg(test)]
pub const SM_Y_VIRTUAL_SCREEN: i32 = 77;
/// `SM_CXVIRTUALSCREEN`.
pub const SM_CX_VIRTUAL_SCREEN: i32 = 78;
/// `SM_CYVIRTUALSCREEN`.
pub const SM_CY_VIRTUAL_SCREEN: i32 = 79;
/// `SM_CXICON` — the side of a large icon, at the system DPI, or at the
/// DPI `GetSystemMetricsForDpi` is given.
pub const SM_CX_ICON: i32 = 11;
/// `SM_CXSMICON` — the side of a small icon, as [`SM_CX_ICON`].
pub const SM_CX_SM_ICON: i32 = 49;
/// `ICON_BIG`, the `wParam` of `WM_SETICON` for the icon the taskbar and
/// the task switcher show.
pub const ICON_BIG: usize = 1;
/// `ICON_SMALL`, the `wParam` of `WM_SETICON` for the caption's icon.
pub const ICON_SMALL: usize = 0;

/// `RT_GROUP_ICON`, the resource type of an icon as a whole: one entry per
/// icon, naming the images of each size inside it. Passed as an integer
/// resource id.
pub const RT_GROUP_ICON: usize = 14;
/// `IMAGE_ICON`, what `LoadImageW` is asked to load.
pub const IMAGE_ICON: u32 = 1;
/// `LOAD_LIBRARY_AS_DATAFILE | LOAD_LIBRARY_AS_IMAGE_RESOURCE`: a module
/// mapped for its resources alone, with none of its code run.
#[cfg(test)]
pub const LOAD_AS_RESOURCES: u32 = 0x0000_0022;

/// `CF_UNICODETEXT` — UTF-16, NUL-terminated, and the only text format
/// worth writing.
///
/// The system **synthesizes** `CF_TEXT` and `CF_OEMTEXT` from it on demand
/// and synthesizes it back from them, which is why this backend has no
/// equivalent of X11's `TARGETS` negotiation for text: Windows does that
/// negotiation itself, in the window station, for the one format everybody
/// agrees on.
pub const CF_UNICODETEXT: u32 = 13;

/// `CF_HDROP` — a file list, the block behind an `HDROP`, which is what
/// Explorer's "copy" puts on the clipboard. Read with `DragQueryFileW`,
/// exactly as a `WM_DROPFILES` handle is.
pub const CF_HDROP: u32 = 15;

/// `GMEM_MOVEABLE` — the allocation flag `SetClipboardData` requires.
///
/// A clipboard payload is handed to the *system*, which may move or discard
/// it, so it is reached through `GlobalLock` rather than as a pointer.
pub const GMEM_MOVEABLE: u32 = 0x0002;

/// The `iFile` that asks `DragQueryFileW` for the file **count** rather
/// than for a path. `0xFFFFFFFF` in the SDK, where the parameter is a
/// `UINT`.
pub const DRAG_QUERY_COUNT: u32 = 0xFFFF_FFFF;

/// `MAPVK_VK_TO_CHAR` — the unshifted character a virtual key produces in
/// the current layout, with no dead-key side effect.
pub const MAPVK_VK_TO_CHAR: u32 = 2;
/// `MAPVK_VK_TO_VSC_EX` — the scan code a virtual key sits on in the
/// current layout, with an `E0` or `E1` prefix in the high byte where the
/// call knows one.
pub const MAPVK_VK_TO_VSC_EX: u32 = 4;

/// `VK_SHIFT`-adjacent virtual keys, left and right told apart.
///
/// The AltGr disambiguation in
/// [`keys::modifiers`](crate::win32::keys::modifiers) depends on seeing
/// *which* Control is down, so it reads these first and the unsided
/// [`VK_SHIFT`]/[`VK_CONTROL`]/[`VK_MENU`] only where they add a key.
pub const VK_L_SHIFT: usize = 0xA0;
/// See [`VK_L_SHIFT`].
pub const VK_R_SHIFT: usize = 0xA1;
/// See [`VK_L_SHIFT`].
pub const VK_L_CONTROL: usize = 0xA2;
/// See [`VK_L_SHIFT`].
pub const VK_R_CONTROL: usize = 0xA3;
/// See [`VK_L_SHIFT`]. `VK_MENU` is Windows' name for Alt.
pub const VK_L_MENU: usize = 0xA4;
/// See [`VK_L_SHIFT`].
pub const VK_R_MENU: usize = 0xA5;
/// `VK_SHIFT`: either Shift, which Windows sets with a sided one and
/// alone for a key injected by this unsided virtual key.
pub const VK_SHIFT: usize = 0x10;
/// `VK_CONTROL`. See [`VK_SHIFT`].
pub const VK_CONTROL: usize = 0x11;
/// `VK_MENU`: Alt. See [`VK_SHIFT`].
pub const VK_MENU: usize = 0x12;
/// `VK_LWIN`.
pub const VK_L_WIN: usize = 0x5B;
/// `VK_RWIN`.
pub const VK_R_WIN: usize = 0x5C;
/// `VK_CAPITAL` — Caps Lock, read for its *toggle* bit.
pub const VK_CAPITAL: usize = 0x14;
/// `VK_NUMLOCK`, likewise.
pub const VK_NUM_LOCK: usize = 0x90;
/// `VK_PROCESSKEY` — the virtual key a `WM_KEYDOWN` carries in place of
/// the real one when an input method consumed the keystroke. A `u16`
/// because it is compared with a key message's `wParam`, not used as an
/// index into a keyboard-state snapshot.
pub const VK_PROCESS_KEY: u16 = 0xE5;

/// The `WMSZ_*` edge a `WM_SIZING` is being dragged by.
pub const WMSZ_LEFT: usize = 1;
/// See [`WMSZ_LEFT`].
pub const WMSZ_RIGHT: usize = 2;
/// See [`WMSZ_LEFT`].
pub const WMSZ_TOP: usize = 3;
/// See [`WMSZ_LEFT`].
pub const WMSZ_TOP_LEFT: usize = 4;
/// See [`WMSZ_LEFT`].
pub const WMSZ_TOP_RIGHT: usize = 5;
/// See [`WMSZ_LEFT`].
pub const WMSZ_BOTTOM: usize = 6;
/// See [`WMSZ_LEFT`].
pub const WMSZ_BOTTOM_LEFT: usize = 7;
/// See [`WMSZ_LEFT`].
pub const WMSZ_BOTTOM_RIGHT: usize = 8;
