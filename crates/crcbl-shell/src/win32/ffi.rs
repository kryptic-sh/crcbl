//! Hand-written FFI to `user32`, `gdi32`, `shcore`, `shell32`, `imm32`,
//! `dwmapi`, `ole32` and `kernel32`, and the wire structures the Win32 backend
//! passes across it.
//!
//! # Decision: `#[link]`, not `dlopen` — the opposite of the two Linux backends
//!
//! `x11::ffi` and `wayland::ffi` both load their libraries with `dlopen`, and
//! both state the same reason: the registry in [`backend`](crate::backend) is a
//! fall-through list, so an entry has to be able to fail at *runtime*. A
//! `DT_NEEDED` on `libwayland-client.so.0` kills the process in `ld.so` before
//! [`open`](crate::open) runs, on any machine that does not have it — and a
//! machine without libwayland is an ordinary machine.
//!
//! **That premise does not hold here, and the asymmetry is deliberate rather
//! than an oversight.** `user32.dll`, `gdi32.dll`, `shell32.dll`, `imm32.dll`,
//! `ole32.dll` and `kernel32.dll` are part of the operating system: a Windows
//! that lacks them is not a Windows this engine failed to support, it is a
//! Windows that cannot run any process at all. `shcore.dll` ships with every
//! Windows since 8.1 and `dwmapi.dll` with every one since Vista, both below
//! this backend's floor. There is nothing for a runtime
//! probe to discover, and `LoadLibraryW` + `GetProcAddress` for the system
//! libraries would buy exactly one thing: a fallible code path with no failure.
//!
//! The registry consequence is the one that matters and it is satisfied:
//! Windows has a single backend, so there is no fall-through to protect. If a
//! second Windows backend is ever added, the entry that must be able to fail is
//! *that* one.
//!
//! # Decision: Windows 10 version 1607 is the floor
//!
//! Set by DPI, not by anything else here. The windowing rules in
//! `docs/backends.md` require
//! "one `scale_factor` concept over … per-monitor-v2 (Windows)", and the three
//! APIs that make per-monitor DPI work — `SetProcessDpiAwarenessContext`,
//! `GetDpiForWindow` and `AdjustWindowRectExForDpi` — all arrive in 1607.
//! `GetPointerType` and the `WM_POINTER*` messages are Windows 8, below the
//! floor; everything else this module declares is Windows XP-era.
//!
//! One wrinkle is worth stating rather than discovering: the *awareness context
//! value* [`DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2`](value::DPI_PER_MONITOR_AWARE_V2)
//! is documented from 1703, one release after the function that takes it. On a
//! 1607 host the call therefore fails with `ERROR_INVALID_PARAMETER` instead of
//! being missing, which is why
//! `shell::set_dpi_awareness` inspects
//! `GetLastError` rather than treating a `FALSE` return as fatal. Below 1607
//! the process fails to *start*, in the loader, exactly as the Linux backends'
//! `dlopen` argument predicts — and that is the price of linking, paid
//! knowingly on a platform where the libraries cannot be absent.
//!
//! # What is deliberately not declared
//!
//! | Not used | What it would buy | Why not |
//! | --- | --- | --- |
//! | `EnumDisplayDevicesW` | a monitor's marketing name | it usually answers "Generic PnP Monitor", which is worse than the device name for telling two displays apart |
//! | `ToUnicode` | the character a key produces | it **consumes** dead-key state, so calling it would eat the accent `WM_CHAR` was about to deliver. [`MapVirtualKeyW`] with `MAPVK_VK_TO_CHAR` answers the same question without side effects |
//! | `GetAsyncKeyState` | modifier state | it reads the hardware *now*, not at the message's time. [`GetKeyboardState`] is the snapshot that belongs to the message being processed |
//! | `RegisterDragDrop` and `IDropTarget` | drag *feedback* — a drop cursor, hover highlighting, non-file formats | it is COM: `OleInitialize`, a hand-written vtable, `IUnknown` reference counting and an apartment this crate does not own. `WM_DROPFILES` delivers the file paths the seam asks for; see `win32::dnd` for the whole comparison |
//! | `SetClipboardData` with a null handle | delayed rendering — claim the format now, produce the bytes when asked | the owner must answer `WM_RENDERFORMAT` **synchronously, from the window procedure**, and this backend's procedure records rather than acts for the reason its own docs give. See `win32::clipboard` |
//! | `AddClipboardFormatListener` | a "the clipboard changed" event | the seam has no such event, and a backend that invented one would be the only implementation of it |
//! | `SetTimer` | a frame during a modal resize loop | see the `win32` module docs — it needs a callback the seam does not have |

#![allow(non_snake_case)]

use core::ffi::c_void;

mod functions;
pub mod value;

#[cfg(all(target_os = "windows", feature = "accesskit"))]
pub use functions::GetFocus;
pub use functions::wide;
#[cfg(target_os = "windows")]
pub use functions::{
    AdjustWindowRectExForDpi,
    ClientToScreen,
    ClipCursor,
    CloseClipboard,
    CloseHandle,
    CoInitializeEx,
    CoUninitialize,
    CombineRgn,
    CreateEventW,
    CreateRectRgn,
    CreateWaitableTimerExW,
    CreateWindowExW,
    DefWindowProcW,
    DeleteObject,
    DestroyIcon,
    DestroyWindow,
    DispatchMessageW,
    DisplayConfigGetDeviceInfo,
    DragAcceptFiles,
    DragFinish,
    DragQueryFileW,
    DragQueryPoint,
    DwmSetWindowAttribute,
    EmptyClipboard,
    EnumDisplayMonitors,
    EnumDisplaySettingsW,
    EnumResourceNamesW,
    GetClientRect,
    GetClipboardData,
    GetCursorPos,
    GetDisplayConfigBufferSizes,
    GetDpiForMonitor,
    GetDpiForWindow,
    GetForegroundWindow,
    GetKeyboardState,
    GetLastError,
    GetMessageTime,
    GetModuleHandleW,
    GetMonitorInfoW,
    GetPointerType,
    GetRawInputData,
    GetRawInputDeviceInfoW,
    GetStockObject,
    GetSystemMetrics,
    GetSystemMetricsForDpi,
    GetWindowLongPtrW,
    GetWindowPlacement,
    GetWindowRect,
    GlobalAlloc,
    GlobalFree,
    GlobalLock,
    GlobalSize,
    GlobalUnlock,
    ImmAssociateContextEx,
    ImmGetCompositionStringW,
    ImmGetContext,
    ImmReleaseContext,
    ImmSetCandidateWindow,
    ImmSetCompositionWindow,
    IsIconic,
    IsWindowVisible,
    LoadCursorW,
    LoadImageW,
    MapVirtualKeyW,
    MonitorFromPoint,
    MonitorFromWindow,
    MsgWaitForMultipleObjectsEx,
    OpenClipboard,
    PeekMessageW,
    QueryDisplayConfig,
    RegisterClassExW,
    RegisterClipboardFormatW,
    RegisterRawInputDevices,
    ReleaseCapture,
    SHAppBarMessage,
    ScreenToClient,
    SendMessageW,
    SetCapture,
    SetClipboardData,
    SetCursor,
    SetCursorPos,
    SetEvent,
    SetForegroundWindow,
    SetProcessDpiAwarenessContext,
    SetThreadExecutionState,
    SetWaitableTimer,
    SetWindowLongPtrW,
    SetWindowPlacement,
    SetWindowPos,
    SetWindowRgn,
    SetWindowTextW,
    ShellExecuteW,
    ShowCursor,
    ShowWindow,
    TrackMouseEvent,
    TranslateMessage,
    tick_nanos,
};
#[cfg(all(target_os = "windows", test))]
pub use functions::{
    FreeLibrary,
    GetClipCursor,
    GetOpenClipboardWindow,
    GetQueueStatus,
    LoadLibraryExW,
    PostMessageW,
};
#[cfg(target_os = "windows")]
pub use value::appbar;
pub use value::{
    dwm,
    msg,
    style,
};

// ---------------------------------------------------------------------------
// Scalar aliases
// ---------------------------------------------------------------------------

/// Every Win32 handle this backend touches: `HWND`, `HINSTANCE`, `HMONITOR`,
/// `HCURSOR`, `HBRUSH`, `HMENU`, `HDC`.
///
/// One alias rather than a newtype per kind, for the reason the X11 backend
/// uses one `Cookie` for every `xcb_*_cookie_t`: they are the same thing on the
/// wire, and the type system cannot check which one a message actually carried.
/// Where a distinction matters it is in the parameter name.
pub type Handle = *mut c_void;

/// `WPARAM`.
pub type Wparam = usize;
/// `LPARAM`.
pub type Lparam = isize;
/// `LRESULT`.
pub type Lresult = isize;
/// `BOOL` — zero is false, anything else is true. **Not** `bool`: Win32
/// functions return `TRUE` as `1` but callbacks may return any non-zero value,
/// and `bool` has exactly two valid bit patterns.
pub type Bool32 = i32;

/// `WNDPROC`.
pub type WindowProc = unsafe extern "system" fn(Handle, u32, Wparam, Lparam) -> Lresult;

/// `MONITORENUMPROC`.
pub type MonitorEnumProc = unsafe extern "system" fn(Handle, Handle, *mut Rect, Lparam) -> Bool32;

/// `ENUMRESNAMEPROCW`: one resource's name, which is an integer id in the low
/// word when its high bits are zero and a NUL-terminated string otherwise.
pub type EnumResNameProc =
    unsafe extern "system" fn(Handle, *const u16, *mut u16, Lparam) -> Bool32;

// ---------------------------------------------------------------------------
// Structures
// ---------------------------------------------------------------------------

/// `RECT` — left, top, right, bottom, and the right/bottom edges are
/// **exclusive**.
///
/// The single most common Win32 mistake is treating it as a position and a
/// size; it is two corners, and `GetClientRect` always answers with a zero
/// origin.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    /// Left edge, inclusive.
    pub left: i32,
    /// Top edge, inclusive.
    pub top: i32,
    /// Right edge, exclusive.
    pub right: i32,
    /// Bottom edge, exclusive.
    pub bottom: i32,
}

impl Rect {
    /// Width, clamped at zero — a rectangle whose right edge is left of its
    /// left one is degenerate rather than negative-width.
    pub const fn width(self) -> i32 {
        if self.right > self.left {
            self.right - self.left
        } else {
            0
        }
    }

    /// Height, on the same terms as [`width`](Self::width).
    pub const fn height(self) -> i32 {
        if self.bottom > self.top {
            self.bottom - self.top
        } else {
            0
        }
    }

    /// The overlap of two rectangles, degenerate when they do not touch.
    ///
    /// Here because **`ClipCursor` intersects with the virtual screen** before
    /// applying: a window wider than the desktop gets a clip narrower than its
    /// client area, and nothing reports that it happened. A test that asserts
    /// the clip equals the client rectangle is therefore asserting something the
    /// API does not promise; one that asserts it equals this is asserting what
    /// it does.
    ///
    /// Test-only, because the backend never has to compute the clamp — the
    /// system applies it — and only a test has to *predict* it.
    #[cfg(test)]
    pub const fn intersect(self, other: Self) -> Self {
        let left = if self.left > other.left {
            self.left
        } else {
            other.left
        };
        let top = if self.top > other.top {
            self.top
        } else {
            other.top
        };
        let right = if self.right < other.right {
            self.right
        } else {
            other.right
        };
        let bottom = if self.bottom < other.bottom {
            self.bottom
        } else {
            other.bottom
        };
        Self {
            left,
            top,
            right,
            bottom,
        }
    }
}

/// `APPBARDATA`: what every `SHAppBarMessage` call reads and writes.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct AppBarData {
    /// The structure's own size, which the shell checks.
    pub cb_size: u32,
    /// The appbar's window.
    pub hwnd: Handle,
    /// The message the shell sends the appbar its `ABN_*` notifications in.
    pub callback_message: u32,
    /// An `ABE_*` edge.
    pub edge: u32,
    /// The appbar's rectangle, in desktop pixels.
    pub rc: Rect,
    /// Message-specific.
    pub l_param: Lparam,
}

impl AppBarData {
    /// One for `hwnd`, with every other field zero.
    pub fn new(hwnd: Handle) -> Self {
        Self {
            cb_size: size_of::<Self>() as u32,
            hwnd,
            callback_message: 0,
            edge: 0,
            rc: Rect::default(),
            l_param: 0,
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

/// `MSG`.
///
/// `l_private` is declared by `winuser.h` only under `_MAC`; on x64 it sits in
/// what is otherwise the structure's tail padding, so the struct is 48 bytes
/// either way. Declaring it is free, and reading a message into a buffer the
/// system considers larger than ours is the failure that is not free.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Msg {
    /// Window the message is for, or null for a thread message.
    pub hwnd: Handle,
    /// `WM_*`.
    pub message: u32,
    /// First parameter.
    pub w_param: Wparam,
    /// Second parameter.
    pub l_param: Lparam,
    /// `GetTickCount` milliseconds when the message was posted — the clock
    /// [`TimeBase`](super::TimeBase) rebases.
    pub time: u32,
    /// Cursor position in screen coordinates when the message was posted.
    pub pt: Point,
    /// Undocumented tail; see the type docs.
    pub l_private: u32,
}

// The derived `Default` zeroes every field, including the `Handle`, which is
// what `PeekMessageW` expects to be handed: it writes the whole structure and
// reads none of it.

/// `WNDCLASSEXW`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct WndClassExW {
    /// `size_of::<WndClassExW>()`, which the system validates.
    pub cb_size: u32,
    /// `CS_*` class styles.
    pub style: u32,
    /// The window procedure.
    pub lpfn_wnd_proc: WindowProc,
    /// Extra bytes after the class structure. Zero.
    pub cb_cls_extra: i32,
    /// Extra bytes after each window instance. Zero — this backend keeps its
    /// per-window state in `GWLP_USERDATA` instead; see [`super::proc`].
    pub cb_wnd_extra: i32,
    /// Module that owns the class.
    pub h_instance: Handle,
    /// Large icon. Null: the default is used.
    pub h_icon: Handle,
    /// Class cursor.
    pub h_cursor: Handle,
    /// Background brush.
    pub hbr_background: Handle,
    /// Menu resource name. Null.
    pub lpsz_menu_name: *const u16,
    /// Class name, NUL-terminated UTF-16.
    pub lpsz_class_name: *const u16,
    /// Small icon. Null.
    pub h_icon_sm: Handle,
}

/// `CREATESTRUCTW`, of which this backend reads exactly one field.
///
/// [`lp_create_params`](Self::lp_create_params) is how the `lpParam` handed to
/// `CreateWindowExW` reaches the window procedure, and it is the only way:
/// `WM_NCCREATE` arrives before `CreateWindowExW` has returned, so there is no
/// `HWND` to have stored anything against yet.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct CreateStructW {
    /// The `lpParam` argument of `CreateWindowExW`.
    pub lp_create_params: *mut c_void,
    /// Module handle.
    pub h_instance: Handle,
    /// Menu handle.
    pub h_menu: Handle,
    /// Parent window.
    pub hwnd_parent: Handle,
    /// Height.
    pub cy: i32,
    /// Width.
    pub cx: i32,
    /// Top.
    pub y: i32,
    /// Left.
    pub x: i32,
    /// Window style.
    pub style: i32,
    /// Window name.
    pub lpsz_name: *const u16,
    /// Class name.
    pub lpsz_class: *const u16,
    /// Extended style.
    pub dw_ex_style: u32,
}

/// `MINMAXINFO` — what `WM_GETMINMAXINFO` asks the window to fill in.
///
/// The two fields that matter are the **track** sizes, which bound an
/// interactive resize. `pt_max_size` bounds a *maximize* and is deliberately
/// left alone: a maximized window that is smaller than the monitor because a
/// size constraint said so is not what a maximize button means.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct MinMaxInfo {
    /// Reserved.
    pub pt_reserved: Point,
    /// Size of a maximized window.
    pub pt_max_size: Point,
    /// Position of a maximized window.
    pub pt_max_position: Point,
    /// Smallest the user may drag the window to, in **window** pixels.
    pub pt_min_track_size: Point,
    /// Largest the user may drag the window to, in **window** pixels.
    pub pt_max_track_size: Point,
}

/// `WINDOWPLACEMENT` — the whole of a window's restored geometry and show
/// state.
///
/// Saved on the way into borderless and restored on the way out, because
/// remembering only the window rectangle loses whether the window was
/// maximized, and restoring a maximized window as a floating one of the same
/// size is visibly wrong.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct WindowPlacement {
    /// `size_of::<WindowPlacement>()`, which the system validates.
    pub length: u32,
    /// `WPF_*` flags.
    pub flags: u32,
    /// `SW_*` show state.
    pub show_cmd: u32,
    /// Minimized position.
    pub pt_min_position: Point,
    /// Maximized position.
    pub pt_max_position: Point,
    /// Restored rectangle, in workspace coordinates.
    pub rc_normal_position: Rect,
}

/// `MONITORINFOEXW`.
///
/// The `EX` half is [`sz_device`](Self::sz_device), and it is why this is the
/// structure used rather than plain `MONITORINFO`: the device name is the only
/// stable per-monitor identity Win32 offers without a second API, and
/// [`MonitorId`](crate::MonitorId) must not be reused within a session.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct MonitorInfoExW {
    /// `size_of::<MonitorInfoExW>()`, which selects the `EX` form.
    pub cb_size: u32,
    /// The monitor's rectangle in virtual-screen coordinates.
    pub rc_monitor: Rect,
    /// The same, minus taskbars and appbars.
    pub rc_work: Rect,
    /// `MONITORINFOF_PRIMARY`.
    pub dw_flags: u32,
    /// `\\.\DISPLAY1` and friends, NUL-padded.
    pub sz_device: [u16; 32],
}

impl Default for MonitorInfoExW {
    fn default() -> Self {
        Self {
            cb_size: size_of::<Self>() as u32,
            rc_monitor: Rect::default(),
            rc_work: Rect::default(),
            dw_flags: 0,
            sz_device: [0; 32],
        }
    }
}

/// `DEVMODEW`, flattened.
///
/// The two unions in the real structure are each replaced by their display
/// arm, because this backend reads exactly one field out of it —
/// [`dm_display_frequency`](Self::dm_display_frequency) — and an arm only a
/// printer driver writes is layout, not meaning. The layout assertions in this
/// module's tests are what make that safe: get the padding wrong and every
/// field after the mistake is read from the wrong offset, which produces a
/// plausible number rather than a crash.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct DevModeW {
    /// Device name.
    pub dm_device_name: [u16; 32],
    /// Structure version.
    pub dm_spec_version: u16,
    /// Driver version.
    pub dm_driver_version: u16,
    /// `size_of::<DevModeW>()`, which the driver validates.
    pub dm_size: u16,
    /// Extra driver bytes after this structure. Zero.
    pub dm_driver_extra: u16,
    /// Which fields are meaningful.
    pub dm_fields: u32,
    /// Where the display sits on the virtual desktop: `dmPosition`, the start
    /// of the printer/display union's display arm. The printer arm,
    /// `dmOrientation` to `dmPrintQuality`, covers the same bytes as this
    /// field and the two after it.
    pub dm_position: Point,
    /// `DMDO_*` rotation.
    pub dm_display_orientation: u32,
    /// `DMDFO_*` scaling, for a fixed-resolution output.
    pub dm_display_fixed_output: u32,
    /// Colour.
    pub dm_color: i16,
    /// Duplex.
    pub dm_duplex: i16,
    /// Y resolution.
    pub dm_y_resolution: i16,
    /// TrueType option.
    pub dm_tt_option: i16,
    /// Collation.
    pub dm_collate: i16,
    /// Form name.
    pub dm_form_name: [u16; 32],
    /// Logical pixels per inch.
    pub dm_log_pixels: u16,
    /// Bits per pixel.
    pub dm_bits_per_pel: u32,
    /// Width in pixels.
    pub dm_pels_width: u32,
    /// Height in pixels.
    pub dm_pels_height: u32,
    /// The display-flags/n-up union, both of whose arms are a `DWORD`.
    pub dm_display_flags: u32,
    /// **Refresh rate in whole hertz.** The only field this backend reads.
    pub dm_display_frequency: u32,
    /// ICM method.
    pub dm_icm_method: u32,
    /// ICM intent.
    pub dm_icm_intent: u32,
    /// Media type.
    pub dm_media_type: u32,
    /// Dither type.
    pub dm_dither_type: u32,
    /// Reserved.
    pub dm_reserved1: u32,
    /// Reserved.
    pub dm_reserved2: u32,
    /// Panning width.
    pub dm_panning_width: u32,
    /// Panning height.
    pub dm_panning_height: u32,
}

impl Default for DevModeW {
    fn default() -> Self {
        // Zeroed apart from `dm_size`, which is how the driver knows which
        // fields of which generation of the structure it may write.
        Self {
            dm_device_name: [0; 32],
            dm_spec_version: 0,
            dm_driver_version: 0,
            dm_size: size_of::<Self>() as u16,
            dm_driver_extra: 0,
            dm_fields: 0,
            dm_position: Point::default(),
            dm_display_orientation: 0,
            dm_display_fixed_output: 0,
            dm_color: 0,
            dm_duplex: 0,
            dm_y_resolution: 0,
            dm_tt_option: 0,
            dm_collate: 0,
            dm_form_name: [0; 32],
            dm_log_pixels: 0,
            dm_bits_per_pel: 0,
            dm_pels_width: 0,
            dm_pels_height: 0,
            dm_display_flags: 0,
            dm_display_frequency: 0,
            dm_icm_method: 0,
            dm_icm_intent: 0,
            dm_media_type: 0,
            dm_dither_type: 0,
            dm_reserved1: 0,
            dm_reserved2: 0,
            dm_panning_width: 0,
            dm_panning_height: 0,
        }
    }
}

/// `LUID` — a locally unique identifier; here, which adapter (GPU) a
/// `QueryDisplayConfig` path or mode belongs to.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Luid {
    /// Low 32 bits.
    pub low_part: u32,
    /// High 32 bits.
    pub high_part: i32,
}

/// `DISPLAYCONFIG_2DREGION` — a width and height, with no position.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DisplayConfig2dRegion {
    /// Width in pixels.
    pub cx: u32,
    /// Height in pixels.
    pub cy: u32,
}

/// `DISPLAYCONFIG_RATIONAL` — a numerator over a denominator, the exact form
/// `QueryDisplayConfig` reports a signal rate in.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DisplayConfigRational {
    /// Numerator.
    pub numerator: u32,
    /// Denominator.
    pub denominator: u32,
}

impl DisplayConfigRational {
    /// The rate this rational expresses in millihertz, truncated, or `None`
    /// for a degenerate rational (a zero numerator or denominator).
    ///
    /// `divider` is the signal's `vSyncFreqDivider` (0 for a progressive
    /// mode): when non-zero, the rate is the rational divided by it, which is
    /// the interlaced case. 60000/1001 → 59940, the 59.94 Hz mode
    /// `EnumDisplaySettingsW` reports as the integer 60.
    pub const fn millihertz(self, divider: u32) -> Option<u32> {
        if self.numerator == 0 || self.denominator == 0 {
            return None;
        }
        let denominator = if divider == 0 {
            self.denominator
        } else {
            self.denominator.saturating_mul(divider)
        };
        if denominator == 0 {
            return None;
        }
        Some(self.numerator.saturating_mul(1_000) / denominator)
    }
}

/// `DISPLAYCONFIG_VIDEO_SIGNAL_INFO` — the signal a target mode describes.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DisplayConfigVideoSignalInfo {
    /// Pixel clock in hertz.
    pub pixel_rate: u64,
    /// Horizontal sync frequency.
    pub h_sync_freq: DisplayConfigRational,
    /// Vertical sync frequency — the refresh rate, once
    /// [`additional_signal_info`](Self::additional_signal_info)'s divider has
    /// been applied.
    pub v_sync_freq: DisplayConfigRational,
    /// The visible region.
    pub active_size: DisplayConfig2dRegion,
    /// The whole scan-out region.
    pub total_size: DisplayConfig2dRegion,
    /// The `AdditionalSignalInfo` union value: `videoStandard` in the low 16
    /// bits, `vSyncFreqDivider` in bits 16-21.
    pub additional_signal_info: u32,
    /// `DISPLAYCONFIG_SCANLINE_ORDERING`.
    pub scan_line_ordering: i32,
}

/// `DISPLAYCONFIG_TARGET_MODE` — the mode a target (a display) is driving.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DisplayConfigTargetMode {
    /// The signal, including the exact refresh rational.
    pub target_video_signal_info: DisplayConfigVideoSignalInfo,
}

/// `DISPLAYCONFIG_MODE_INFO` — one entry of the mode array `QueryDisplayConfig`
/// fills.
///
/// The tail is a union of a 48-byte `DISPLAYCONFIG_TARGET_MODE` and a 20-byte
/// `DISPLAYCONFIG_SOURCE_MODE`, so [`target_mode`](Self::target_mode) — the
/// larger arm — determines the layout. This backend only reads target modes.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DisplayConfigModeInfo {
    /// `DISPLAYCONFIG_MODE_INFO_TYPE`: target, source or desktop image.
    pub info_type: i32,
    /// The adapter's id for this mode.
    pub id: u32,
    /// The adapter this mode belongs to.
    pub adapter_id: Luid,
    /// The union's larger arm, and therefore the layout; valid only when
    /// `info_type` is `DISPLAYCONFIG_MODE_INFO_TYPE_TARGET`.
    pub target_mode: DisplayConfigTargetMode,
}

/// `DISPLAYCONFIG_PATH_SOURCE_INFO` — the source half of a path.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DisplayConfigPathSourceInfo {
    /// The adapter.
    pub adapter_id: Luid,
    /// The source's id on that adapter.
    pub id: u32,
    /// The `modeInfoIdx` union value: the **source** mode's index in the high
    /// 16 bits, the clone-group id in the low 16.
    pub mode_info_idx: u32,
    /// `DISPLAYCONFIG_SOURCE_IN_USE` and friends.
    pub status_flags: u32,
}

/// `DISPLAYCONFIG_PATH_TARGET_INFO` — the target half of a path.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DisplayConfigPathTargetInfo {
    /// The adapter.
    pub adapter_id: Luid,
    /// The target's id on that adapter.
    pub id: u32,
    /// The `modeInfoIdx` union value: the **target** mode's index in the high
    /// 16 bits, the desktop-mode index in the low 16.
    pub mode_info_idx: u32,
    /// `DISPLAYCONFIG_VIDEO_OUTPUT_TECHNOLOGY`.
    pub output_technology: i32,
    /// `DISPLAYCONFIG_ROTATION`.
    pub rotation: i32,
    /// `DISPLAYCONFIG_SCALING`.
    pub scaling: i32,
    /// The path's own refresh; the target mode's signal carries the exact one.
    pub refresh_rate: DisplayConfigRational,
    /// `DISPLAYCONFIG_SCANLINE_ORDERING`.
    pub scan_line_ordering: i32,
    /// Whether the target is present.
    pub target_available: Bool32,
    /// `DISPLAYCONFIG_TARGET_IN_USE` and friends.
    pub status_flags: u32,
}

impl DisplayConfigPathTargetInfo {
    /// The target mode's index in the mode array `QueryDisplayConfig` filled:
    /// the high 16 bits of [`mode_info_idx`](Self::mode_info_idx), whose low 16
    /// bits are the desktop-mode index and are ignored. `None` for the "no
    /// mode" sentinel, `DISPLAYCONFIG_PATH_TARGET_MODE_IDX_INVALID`.
    pub const fn target_mode_index(self) -> Option<usize> {
        let index = (self.mode_info_idx >> 16) as usize;
        if index == value::DISPLAYCONFIG_PATH_TARGET_MODE_IDX_INVALID as usize {
            None
        } else {
            Some(index)
        }
    }
}

/// `DISPLAYCONFIG_PATH_INFO` — one path: a source driving a target.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DisplayConfigPathInfo {
    /// The source half.
    pub source_info: DisplayConfigPathSourceInfo,
    /// The target half.
    pub target_info: DisplayConfigPathTargetInfo,
    /// `DISPLAYCONFIG_PATH_ACTIVE` and friends.
    pub flags: u32,
}

/// `DISPLAYCONFIG_DEVICE_INFO_HEADER` — the request every
/// `DisplayConfigGetDeviceInfo` call is framed with.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DisplayConfigDeviceInfoHeader {
    /// `DISPLAYCONFIG_DEVICE_INFO_TYPE`: which request this is.
    pub kind: i32,
    /// Size of the request structure, which the system validates.
    pub size: u32,
    /// The adapter the request is about.
    pub adapter_id: Luid,
    /// The source or target id on that adapter.
    pub id: u32,
}

/// `DISPLAYCONFIG_SOURCE_DEVICE_NAME` — the `GET_SOURCE_NAME` request's answer.
///
/// [`view_gdi_device_name`](Self::view_gdi_device_name) is the source's
/// `\\.\DISPLAYn` name — the same string `MONITORINFOEXW::szDevice` carries,
/// which is the identity this backend maps monitors through.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DisplayConfigSourceDeviceName {
    /// The request header, answered in place.
    pub header: DisplayConfigDeviceInfoHeader,
    /// The GDI device name, NUL-padded. `CCHDEVICENAME` = 32.
    pub view_gdi_device_name: [u16; 32],
}

/// `TRACKMOUSEEVENT` — what `TrackMouseEvent` is asked to watch for.
///
/// Needed because **Windows has no `WM_MOUSEENTER`**. A window is told when the
/// pointer leaves and never when it arrives, and only if it asked: this
/// structure is the asking, and it re-arms one shot at a time. See
/// [`proc`](super::proc) for where the entry half is derived from.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct TrackMouse {
    /// `size_of::<TrackMouse>()`, which the system validates.
    pub cb_size: u32,
    /// `TME_*`.
    pub dw_flags: u32,
    /// The window to watch.
    pub hwnd_track: Handle,
    /// Hover timeout, unused without `TME_HOVER`.
    pub dw_hover_time: u32,
}

/// `DROPFILES` — the header of the block an `HDROP` names.
///
/// **Test-only, and deliberately.** The backend never parses this: it reads a
/// drop through `DragQueryFileW`, which is shell32's job precisely because the
/// [`f_wide`](Self::f_wide) ANSI case and the file list's framing are shell32's
/// to own. What a test needs is the other direction — CI has nobody to drag a
/// file onto a window, so the only way to exercise `WM_DROPFILES` at all is to
/// build the block the shell would have handed over and send the message.
///
/// The layout assertion in this module's tests is what makes that synthesis
/// trustworthy: a header of the wrong length puts the file list at an offset
/// `DragQueryFileW` does not look at, and the test would then report zero files
/// and read as a backend bug.
///
/// `shlobj_core.h` declares it under `pshpack1.h`, so the C structure is
/// byte-aligned; this one is 4-aligned with the same size and offsets. That is
/// only safe in the direction it is used — a test writing a block for shell32
/// to read — and would not be for reading a `DROPFILES` out of shell memory.
#[cfg(test)]
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct DropFiles {
    /// Offset of the file list from the start of this structure, in bytes.
    pub p_files: u32,
    /// Where the drop happened, in the window's client coordinates.
    pub pt: Point,
    /// Whether the drop was on the non-client area.
    pub f_nc: Bool32,
    /// **`TRUE` for a `WCHAR` file list**, which is the only kind this engine
    /// produces and the field an ANSI-era sender sets to `FALSE`.
    pub f_wide: Bool32,
}

/// `RAWINPUTDEVICE` — one usage page/usage pair to receive `WM_INPUT` for.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct RawInputDevice {
    /// HID usage page. `0x01` is the generic desktop page.
    pub us_usage_page: u16,
    /// HID usage within the page. `0x02` is the mouse.
    pub us_usage: u16,
    /// `RIDEV_*`.
    pub dw_flags: u32,
    /// Where `WM_INPUT` is delivered. Null means "follow the keyboard focus",
    /// which is what this backend wants — see [`input`](super::input).
    pub hwnd_target: Handle,
}

/// `RAWINPUTHEADER`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct RawInputHeader {
    /// `RIM_TYPE*`.
    pub dw_type: u32,
    /// Size of the whole `RAWINPUT` this heads.
    pub dw_size: u32,
    /// The device that produced it, or null for injected input. What a
    /// [`DeviceId`](crcbl_core::input::DeviceId) is resolved from; see
    /// [`devices`](super::devices).
    pub h_device: Handle,
    /// The `wParam` of the `WM_INPUT` that carried it.
    pub w_param: Wparam,
}

/// `RAWMOUSE`.
///
/// The two-byte hole after [`us_flags`](Self::us_flags) is the C union's
/// alignment, spelled out rather than left to the compiler: the union's first
/// arm is a `ULONG`, so it starts at offset 4 whatever `usFlags` did. Naming it
/// changes nothing the compiler would not have done — `#[repr(C)]` inserts the
/// same two bytes — and it is here so a reader diffing this against `winuser.h`
/// can see that the gap was noticed rather than missed.
///
/// The layout assertion in this module's tests checks every field's offset and
/// width, so a field that is absent, the wrong width or swapped with its
/// neighbour all fail it. That is the real hazard: reading
/// [`l_last_x`](Self::l_last_x) from offset 8 instead of 12 gives half a button
/// mask as a mouse delta, and a plausible number rather than a crash. Same
/// shape as [`DevModeW`]'s, checked the same way.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct RawMouse {
    /// `MOUSE_MOVE_RELATIVE`, `MOUSE_MOVE_ABSOLUTE`, `MOUSE_VIRTUAL_DESKTOP`.
    /// **The field that decides what the two coordinates mean.**
    pub us_flags: u16,
    /// The union's alignment padding.
    pub padding: u16,
    /// `usButtonFlags` in the low half — the `RI_MOUSE_*` edges this report
    /// carries — and `usButtonData`, the wheel delta, in the high half. Not
    /// turned into events: the button *messages* carry position and ordering,
    /// and raw edges would double every click. Read only to say which device a
    /// button message came from.
    pub ul_buttons: u32,
    /// Raw button state, likewise unread.
    pub ul_raw_buttons: u32,
    /// Relative motion, or an absolute coordinate — see
    /// [`us_flags`](Self::us_flags).
    pub l_last_x: i32,
    /// See [`l_last_x`](Self::l_last_x).
    pub l_last_y: i32,
    /// Driver-supplied extra information.
    pub ul_extra_information: u32,
}

/// `COMPOSITIONFORM` — where an input method draws its composition window.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct CompositionForm {
    /// `CFS_*`: which of the two fields below mean anything.
    pub dw_style: u32,
    /// The window's top-left, in client coordinates, for `CFS_POINT`.
    pub pt_current_pos: Point,
    /// The area it may use, in client coordinates, for `CFS_RECT` (not used
    /// here: `CFS_POINT` puts the window at the caret).
    pub rc_area: Rect,
}

/// `CANDIDATEFORM` — where an input method opens its candidate list.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct CandidateForm {
    /// Which candidate list; `0` is the one every input method has.
    pub dw_index: u32,
    /// `CFS_*`.
    pub dw_style: u32,
    /// Where the list goes, in client coordinates.
    pub pt_current_pos: Point,
    /// For `CFS_EXCLUDE`, the area the list must not cover.
    pub rc_area: Rect,
}

/// `RAWKEYBOARD`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct RawKeyboard {
    /// The set 1 scan code, without its prefix — see
    /// [`flags`](Self::flags).
    pub make_code: u16,
    /// `RI_KEY_BREAK` for a release, `RI_KEY_E0`/`RI_KEY_E1` for a prefix.
    pub flags: u16,
    /// Reserved.
    pub reserved: u16,
    /// The virtual key. Not read: the key *message* is what names the symbol.
    pub v_key: u16,
    /// The legacy message this report corresponds to.
    pub message: u32,
    /// Driver-supplied extra information.
    pub extra_information: u32,
}

/// The tail of `RAWINPUT`, narrowed to the two arms this backend registers.
///
/// `RAWHID` is the third arm and variable-length; no HID usage other than the
/// generic mouse and keyboard is registered, so it cannot arrive.
#[repr(C)]
#[derive(Clone, Copy)]
pub union RawInputData {
    /// Valid when the header's `dwType` is `RIM_TYPEMOUSE`.
    pub mouse: RawMouse,
    /// Valid when the header's `dwType` is `RIM_TYPEKEYBOARD`.
    pub keyboard: RawKeyboard,
}

/// `RAWINPUT`.
///
/// The [`header`](Self::header)'s `dwType` is checked before either arm of
/// [`data`](Self::data) is read, which is what makes the union sound rather than
/// hopeful. [`Default`] initializes the larger arm, so every byte of the smaller
/// one is initialized too.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct RawInput {
    /// Type, size and source device.
    pub header: RawInputHeader,
    /// The report, as the header's type says.
    pub data: RawInputData,
}

impl Default for RawInput {
    fn default() -> Self {
        Self {
            header: RawInputHeader::default(),
            data: RawInputData {
                mouse: RawMouse::default(),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The width of the field `select` picks out, read from its type alone —
    /// the function is never called.
    fn field_size<T, F>(_select: fn(&T) -> &F) -> usize {
        size_of::<F>()
    }

    /// Asserts a structure's size and every field's offset and width, one
    /// `field: offset, width;` row per field.
    ///
    /// The destructuring pattern names every row's field and has no `..`, so a
    /// field added to the declaration without a row here fails to compile
    /// rather than going unchecked.
    macro_rules! assert_layout {
        ($ty:ident, $size:literal, { $($field:ident: $offset:literal, $width:literal;)+ }) => {{
            let _every_field_has_a_row: fn($ty) = |value| {
                let $ty { $($field: _),+ } = value;
            };
            assert_eq!(size_of::<$ty>(), $size, concat!("size of ", stringify!($ty)));
            $(
                assert_eq!(
                    core::mem::offset_of!($ty, $field),
                    $offset,
                    concat!("offset of ", stringify!($ty), "::", stringify!($field))
                );
                assert_eq!(
                    field_size(|value: &$ty| &value.$field),
                    $width,
                    concat!("width of ", stringify!($ty), "::", stringify!($field))
                );
            )+
        }};
    }

    /// The layouts, field by field, against what `windows.h` produces on x64.
    ///
    /// Every number is the SDK's own `sizeof`/`offsetof` for the matching
    /// field, printed by a C program built with MSVC 19.44 (`_MSC_FULL_VER`
    /// 194435229) against Windows SDK 10.0.26100.0 for x64. They are the x64
    /// Windows ABI, fixed by it rather than by anything in this crate. Where
    /// the Rust declaration flattens a C union into one field, the row is the
    /// union's extent; where it names bytes C leaves anonymous, the row is
    /// that gap.
    ///
    /// Checking every field's offset, not only the size, is what catches two
    /// same-width fields declared in the wrong order: the size is unchanged,
    /// and each would read the other's value.
    ///
    /// A field of the right width and the wrong type — `u32` where the SDK has
    /// `LONG` — passes here. On Windows, `sdk_layout` checks every field's type,
    /// down the arms of each union flattened here, against the `windows`
    /// crate's declarations, which are generated from Windows' own metadata.
    ///
    /// These run on the host as well as on Windows, because every field is a
    /// fixed-width type or a pointer and 64-bit Linux lays them out
    /// identically — which is the point: a padding mistake in [`DevModeW`]
    /// would read the refresh rate from the wrong offset and report a
    /// plausible number, and that is not something a Windows-only test would
    /// have caught any better.
    #[test]
    fn the_structures_match_the_c_layout() {
        assert_layout!(Rect, 16, {
            left: 0, 4;
            top: 4, 4;
            right: 8, 4;
            bottom: 12, 4;
        });
        assert_layout!(Point, 8, {
            x: 0, 4;
            y: 4, 4;
        });
        assert_layout!(Msg, 48, {
            hwnd: 0, 8;
            message: 8, 4;
            w_param: 16, 8;
            l_param: 24, 8;
            time: 32, 4;
            pt: 36, 8;
            // C's tail padding; see the type docs.
            l_private: 44, 4;
        });
        assert_layout!(WndClassExW, 80, {
            cb_size: 0, 4;
            style: 4, 4;
            lpfn_wnd_proc: 8, 8;
            cb_cls_extra: 16, 4;
            cb_wnd_extra: 20, 4;
            h_instance: 24, 8;
            h_icon: 32, 8;
            h_cursor: 40, 8;
            hbr_background: 48, 8;
            lpsz_menu_name: 56, 8;
            lpsz_class_name: 64, 8;
            h_icon_sm: 72, 8;
        });
        assert_layout!(CreateStructW, 80, {
            lp_create_params: 0, 8;
            h_instance: 8, 8;
            h_menu: 16, 8;
            hwnd_parent: 24, 8;
            cy: 32, 4;
            cx: 36, 4;
            y: 40, 4;
            x: 44, 4;
            style: 48, 4;
            lpsz_name: 56, 8;
            lpsz_class: 64, 8;
            dw_ex_style: 72, 4;
        });
        assert_layout!(MinMaxInfo, 40, {
            pt_reserved: 0, 8;
            pt_max_size: 8, 8;
            pt_max_position: 16, 8;
            pt_min_track_size: 24, 8;
            pt_max_track_size: 32, 8;
        });
        assert_layout!(WindowPlacement, 44, {
            length: 0, 4;
            flags: 4, 4;
            show_cmd: 8, 4;
            pt_min_position: 12, 8;
            pt_max_position: 20, 8;
            rc_normal_position: 28, 16;
        });
        assert_layout!(MonitorInfoExW, 104, {
            cb_size: 0, 4;
            rc_monitor: 4, 16;
            rc_work: 20, 16;
            dw_flags: 36, 4;
            sz_device: 40, 64;
        });
        // The one with two unions in it, and the one whose fields are read
        // past the padding.
        assert_layout!(DevModeW, 220, {
            dm_device_name: 0, 64;
            dm_spec_version: 64, 2;
            dm_driver_version: 66, 2;
            dm_size: 68, 2;
            dm_driver_extra: 70, 2;
            dm_fields: 72, 4;
            // The printer/display union's display arm. The probe printed the
            // union's extent, 76 for 16 bytes; these rows split it at the
            // arm's members, which `sdk_layout` checks against the SDK.
            dm_position: 76, 8;
            dm_display_orientation: 84, 4;
            dm_display_fixed_output: 88, 4;
            dm_color: 92, 2;
            dm_duplex: 94, 2;
            dm_y_resolution: 96, 2;
            dm_tt_option: 98, 2;
            dm_collate: 100, 2;
            dm_form_name: 102, 64;
            dm_log_pixels: 166, 2;
            dm_bits_per_pel: 168, 4;
            dm_pels_width: 172, 4;
            dm_pels_height: 176, 4;
            // `dmDisplayFlags` / `dmNup`.
            dm_display_flags: 180, 4;
            dm_display_frequency: 184, 4;
            dm_icm_method: 188, 4;
            dm_icm_intent: 192, 4;
            dm_media_type: 196, 4;
            dm_dither_type: 200, 4;
            dm_reserved1: 204, 4;
            dm_reserved2: 208, 4;
            dm_panning_width: 212, 4;
            dm_panning_height: 216, 4;
        });

        // The `QueryDisplayConfig` structures, read for the exact refresh
        // rate. A wrong one reads a plausible wrong rate: an offset mistake in
        // `DisplayConfigVideoSignalInfo` would report 59.94 Hz as something
        // only a CRT ran at, and the whole point of asking `QueryDisplayConfig`
        // is that `EnumDisplaySettingsW` already rounds.
        assert_layout!(Luid, 8, {
            low_part: 0, 4;
            high_part: 4, 4;
        });
        assert_layout!(DisplayConfig2dRegion, 8, {
            cx: 0, 4;
            cy: 4, 4;
        });
        assert_layout!(DisplayConfigRational, 8, {
            numerator: 0, 4;
            denominator: 4, 4;
        });
        assert_layout!(DisplayConfigVideoSignalInfo, 48, {
            pixel_rate: 0, 8;
            h_sync_freq: 8, 8;
            v_sync_freq: 16, 8;
            active_size: 24, 8;
            total_size: 32, 8;
            // `AdditionalSignalInfo` / `videoStandard`.
            additional_signal_info: 40, 4;
            scan_line_ordering: 44, 4;
        });
        assert_layout!(DisplayConfigTargetMode, 48, {
            target_video_signal_info: 0, 48;
        });
        assert_layout!(DisplayConfigModeInfo, 64, {
            info_type: 0, 4;
            id: 4, 4;
            adapter_id: 8, 8;
            // The union's `targetMode`, its largest arm: `sourceMode` and
            // `desktopImageInfo` are smaller and start at the same offset.
            target_mode: 16, 48;
        });
        assert_layout!(DisplayConfigPathSourceInfo, 20, {
            adapter_id: 0, 8;
            id: 8, 4;
            mode_info_idx: 12, 4;
            status_flags: 16, 4;
        });
        assert_layout!(DisplayConfigPathTargetInfo, 48, {
            adapter_id: 0, 8;
            id: 8, 4;
            mode_info_idx: 12, 4;
            output_technology: 16, 4;
            rotation: 20, 4;
            scaling: 24, 4;
            refresh_rate: 28, 8;
            scan_line_ordering: 36, 4;
            target_available: 40, 4;
            status_flags: 44, 4;
        });
        assert_layout!(DisplayConfigPathInfo, 72, {
            source_info: 0, 20;
            target_info: 20, 48;
            flags: 68, 4;
        });
        assert_layout!(DisplayConfigDeviceInfoHeader, 20, {
            kind: 0, 4;
            size: 4, 4;
            adapter_id: 8, 8;
            id: 16, 4;
        });
        assert_layout!(DisplayConfigSourceDeviceName, 84, {
            header: 0, 20;
            view_gdi_device_name: 20, 64;
        });

        // The input structures. `RAWMOUSE` is the one that matters: its
        // `usFlags` is followed by two bytes of union alignment, and reading
        // `lLastX` from offset 6 instead of 12 would produce a delta made of
        // half a button mask — a plausible number, never a crash.
        assert_layout!(TrackMouse, 24, {
            cb_size: 0, 4;
            dw_flags: 4, 4;
            hwnd_track: 8, 8;
            dw_hover_time: 16, 4;
        });
        assert_layout!(RawInputDevice, 16, {
            us_usage_page: 0, 2;
            us_usage: 2, 2;
            dw_flags: 4, 4;
            hwnd_target: 8, 8;
        });
        assert_layout!(RawInputHeader, 24, {
            dw_type: 0, 4;
            dw_size: 4, 4;
            h_device: 8, 8;
            w_param: 16, 8;
        });
        assert_layout!(RawMouse, 24, {
            us_flags: 0, 2;
            // The gap before the union, which C leaves unnamed.
            padding: 2, 2;
            // `ulButtons` / `usButtonFlags` + `usButtonData`.
            ul_buttons: 4, 4;
            ul_raw_buttons: 8, 4;
            l_last_x: 12, 4;
            l_last_y: 16, 4;
            ul_extra_information: 20, 4;
        });
        assert_layout!(RawKeyboard, 16, {
            make_code: 0, 2;
            flags: 2, 2;
            reserved: 4, 2;
            v_key: 6, 2;
            message: 8, 4;
            extra_information: 12, 4;
        });
        assert_layout!(RawInput, 48, {
            header: 0, 24;
            data: 24, 24;
        });
        // The union has no row table, since a union pattern names one field;
        // each arm's width is its own structure's, asserted above. `RAWHID`,
        // the arm left out, is smaller than both.
        assert_eq!(size_of::<RawInputData>(), 24);
        assert_eq!(core::mem::offset_of!(RawInput, data.mouse), 24);
        assert_eq!(core::mem::offset_of!(RawInput, data.keyboard), 24);
        assert!(size_of::<RawKeyboard>() <= size_of::<RawMouse>());

        // The input method's placement forms. These rows were printed by the
        // same kind of program against mingw-w64's `imm.h`, built by GCC 16.2
        // for x64, rather than against the Windows SDK: the x64 ABI is the
        // same either way.
        assert_layout!(CompositionForm, 28, {
            dw_style: 0, 4;
            pt_current_pos: 4, 8;
            rc_area: 12, 16;
        });
        assert_layout!(CandidateForm, 32, {
            dw_index: 0, 4;
            dw_style: 4, 4;
            pt_current_pos: 8, 8;
            rc_area: 16, 16;
        });

        // The one a *test* writes rather than reads. A wrong length here puts
        // the file list where `DragQueryFileW` does not look, and the drop test
        // would then report zero files as though the backend had lost them.
        assert_layout!(DropFiles, 20, {
            p_files: 0, 4;
            pt: 4, 8;
            f_nc: 12, 4;
            f_wide: 16, 4;
        });
    }

    #[test]
    fn the_defaults_carry_the_sizes_the_system_validates() {
        // Three structures are self-describing, and a wrong `cbSize` is
        // rejected rather than tolerated — `GetMonitorInfoW` with the plain
        // `MONITORINFO` size silently does not fill in the device name.
        assert_eq!(
            u32::from(DevModeW::default().dm_size),
            size_of::<DevModeW>() as u32
        );
        assert_eq!(
            MonitorInfoExW::default().cb_size,
            size_of::<MonitorInfoExW>() as u32
        );
    }

    #[test]
    fn a_rectangle_is_two_corners_and_never_has_a_negative_size() {
        let rect = Rect {
            left: 100,
            top: 50,
            right: 1380,
            bottom: 770,
        };
        assert_eq!(rect.width(), 1280);
        assert_eq!(rect.height(), 720);
        // Degenerate rather than negative: a window rectangle that has been
        // dragged inside out is zero-sized, and a negative width propagated
        // into a `u32` size would be four billion pixels.
        let inverted = Rect {
            left: 10,
            top: 10,
            right: 0,
            bottom: 0,
        };
        assert_eq!(inverted.width(), 0);
        assert_eq!(inverted.height(), 0);
    }

    #[test]
    fn an_intersection_is_the_overlap_and_is_degenerate_when_there_is_none() {
        // What `ClipCursor` does to a rectangle before applying it, and the
        // reason this exists: the Windows runner's display is 1024×768, which
        // is *smaller* than the default window, so the clip comes back clamped
        // and a test that asserted the client rectangle failed on real, correct
        // behaviour.
        let client = Rect {
            left: 8,
            top: 31,
            right: 1036,
            bottom: 751,
        };
        let screen = Rect {
            left: 0,
            top: 0,
            right: 1024,
            bottom: 768,
        };
        assert_eq!(
            client.intersect(screen),
            Rect {
                left: 8,
                top: 31,
                right: 1024,
                bottom: 751
            },
            "only the edge that overhangs moves"
        );
        assert_eq!(
            client.intersect(client),
            client,
            "a window that fits is not clamped at all"
        );

        // A virtual screen whose origin is negative — a second monitor to the
        // left of the primary — must not be treated as starting at zero.
        let left_monitor = Rect {
            left: -1920,
            top: 0,
            right: -900,
            bottom: 1080,
        };
        let virtual_screen = Rect {
            left: -1920,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        assert_eq!(left_monitor.intersect(virtual_screen), left_monitor);

        // Disjoint rectangles produce a degenerate one rather than a negative
        // width, which `width`/`height` already clamp.
        let elsewhere = Rect {
            left: 4_000,
            top: 4_000,
            right: 5_000,
            bottom: 5_000,
        };
        let empty = client.intersect(elsewhere);
        assert_eq!((empty.width(), empty.height()), (0, 0));
    }

    #[test]
    fn a_string_with_an_interior_nul_has_no_utf16_form() {
        assert_eq!(
            wide("crcbl"),
            Some(vec![0x0063, 0x0072, 0x0063, 0x0062, 0x006C, 0])
        );
        assert_eq!(wide(""), Some(vec![0]));
        // Non-BMP characters become surrogate pairs, which is what UTF-16 is.
        assert_eq!(wide("🎮").map(|text| text.len()), Some(3));
        assert_eq!(wide("save\0nothing"), None);
    }

    #[test]
    fn the_overlapped_window_style_is_the_sum_of_its_parts() {
        // The literal in `winuser.h` is 0x00CF0000, and spelling it as a union
        // of named bits is only correct if it comes to the same number.
        assert_eq!(style::OVERLAPPED_WINDOW, 0x00CF_0000);
        assert_eq!(style::CAPTION, 0x00C0_0000);
        assert_eq!(value::CS_REDRAW, 0x0003);
    }

    #[test]
    fn the_transparency_values_are_the_sdks() {
        // `winuser.h` and `dwmapi.h`. A wrong one is an extended style or an
        // attribute the system ignores, and no call fails to say so.
        assert_eq!(style::EX_NO_REDIRECTION_BITMAP, 0x0020_0000);
        assert_eq!(dwm::WINDOW_CORNER_PREFERENCE, 33);
        assert_eq!(dwm::CORNER_DEFAULT, 0);
        assert_eq!(dwm::CORNER_DO_NOT_ROUND, 1);
        assert_eq!(dwm::BORDER_COLOR, 34);
        assert_eq!(dwm::COLOR_DEFAULT, 0xFFFF_FFFF);
        assert_eq!(dwm::COLOR_NONE, 0xFFFF_FFFE);
        // `wingdi.h`; a wrong mode intersects or subtracts instead.
        assert_eq!(value::RGN_OR, 2);
        assert_eq!(value::REGION_ERROR, 0);
    }

    /// The conversion from `QueryDisplayConfig`'s rational to millihertz, and
    /// the target-mode index extraction. These are the two pure pieces of the
    /// exact-refresh path; `win32::monitors` (Windows-only) only wires them.
    #[test]
    fn a_rational_and_a_mode_index_convert_exactly() {
        // 59.94 Hz — the mode `EnumDisplaySettingsW` reports as the integer 60.
        let ntsc = DisplayConfigRational {
            numerator: 60_000,
            denominator: 1_001,
        };
        assert_eq!(ntsc.millihertz(0), Some(59_940));
        // 60.00 Hz stays exact.
        let sixty = DisplayConfigRational {
            numerator: 60_000,
            denominator: 1_000,
        };
        assert_eq!(sixty.millihertz(0), Some(60_000));
        // A divider halves the rate (interlaced modes), per the structure's
        // `vSyncFreqDivider` contract.
        assert_eq!(sixty.millihertz(2), Some(30_000));
        // Degenerate rationals are "no rate", not zero hertz.
        assert_eq!(DisplayConfigRational::default().millihertz(0), None);
        assert_eq!(
            DisplayConfigRational {
                numerator: 1,
                denominator: 0
            }
            .millihertz(0),
            None
        );

        // The target-mode index is the high 16 bits; 0xffff there is "no mode".
        let with_mode = DisplayConfigPathTargetInfo {
            mode_info_idx: 0x0003_0005, // target mode 3, desktop mode 5
            ..Default::default()
        };
        assert_eq!(with_mode.target_mode_index(), Some(3));
        let without = DisplayConfigPathTargetInfo {
            mode_info_idx: 0xFFFF_0000, // target half is the invalid sentinel
            ..Default::default()
        };
        assert_eq!(without.target_mode_index(), None);
    }
}

#[cfg(all(test, target_os = "windows"))]
mod sdk_layout;
