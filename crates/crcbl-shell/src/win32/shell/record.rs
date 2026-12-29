//! Per-window state kept by [`Win32Shell`].

use core::ffi::c_void;
use core::ptr::NonNull;

#[cfg(doc)]
use crcbl_core::SurfaceTarget;

use crate::{
    CursorIcon,
    DisplayMode,
    LogicalSize,
    PhysicalRect,
    PhysicalSize,
    PointerMode,
    SizeConstraints,
    WindowConfiguration,
};
#[cfg(doc)]
use crate::{
    Shell,
    ShellEvent,
    WindowDesc,
    WindowState,
};

use super::super::ffi::{
    Handle,
    WindowPlacement,
};
use super::super::icon;
use super::super::panel::Panel;
#[cfg(doc)]
use super::Win32Shell;

/// The windowed style and placement a borderless window will be restored to.
///
/// Captured on the way into [`DisplayMode::Borderless`] and applied verbatim on
/// the way out; see [`window`](super::super::window) for why a placement rather than a rectangle.
#[derive(Clone, Copy, Debug)]
pub(in super::super) struct Saved {
    /// `GWL_STYLE` as it was.
    pub style: u32,
    /// `GWL_EXSTYLE` as it was.
    pub ex_style: u32,
    /// Show state, maximized position and restored rectangle.
    pub placement: WindowPlacement,
}

/// One window.
#[derive(Debug)]
pub(in super::super) struct WinWindow {
    /// The `HWND`. Also what [`SurfaceTarget::Win32`] carries.
    pub(super) hwnd: NonNull<c_void>,
    /// The same handle as the integer the raw queue matches on.
    pub key: isize,
    pub(super) title: String,
    /// The **windowed** size that was asked for. Kept because a window created
    /// borderless has no saved placement to be restored to, and
    /// [`apply_mode`](Win32Shell::apply_mode) has to build one; see there.
    pub requested_size: LogicalSize,
    pub(super) requested_mode: DisplayMode,
    pub requested_constraints: SizeConstraints,
    pub resizable: bool,
    /// The window's own DPI. Per window on this platform, unlike X11's global
    /// `Xft.dpi`.
    pub dpi: u32,
    pub scale_factor: f64,
    pub(super) configuration: Option<WindowConfiguration>,
    /// The configuration the system has already told us about, waiting to be
    /// published on the next [`pump`](Shell::pump).
    ///
    /// The same shape as the X11 backend's, and for the same reason: the size
    /// is known synchronously, and the *only* thing making the caller wait is
    /// that [`WindowState::size`] is defined as `None` until a
    /// [`Resized`](ShellEvent::Resized) has been delivered. One pump, not a
    /// round trip, and not an invented delay either.
    pub(super) pending: Option<WindowConfiguration>,
    /// The last size published, so the `WM_SIZE` that arrives during
    /// `CreateWindowExW` does not produce a second, identical
    /// [`Resized`](ShellEvent::Resized).
    pub(super) last_size: Option<PhysicalSize>,
    /// The mode in effect. On Win32 this is whatever was last applied — there
    /// is no window manager to disagree — but the *monitor* in it is read back
    /// rather than assumed.
    pub effective_mode: DisplayMode,
    pub saved: Option<Saved>,
    /// The cursor last asked for: `None` for "never asked", `Some(None)` for
    /// hidden, `Some(Some(icon))` for a shape.
    pub(super) cursor: Option<Option<CursorIcon>>,
    pub(in super::super) pointer_mode: PointerMode,
    pub(in super::super) focused: bool,
    pub(super) visible: bool,
    pub(super) close_pending: bool,
    /// Whether [`WindowDesc::accept_drops`] was set.
    ///
    /// The system already enforces this — no `WS_EX_ACCEPTFILES`, no
    /// `WM_DROPFILES` — so this is the second half of the gate rather than the
    /// gate, and [`dnd`](super::super::dnd) says why a second half is worth having.
    pub(super) accept_drops: bool,
    /// What a panel was created with, or last given by
    /// [`set_panel`](Shell::set_panel), so it can be placed again; `None` for
    /// every other window. See [`panel`](super::super::panel).
    pub(in super::super) panel: Option<Panel>,
    /// A panel's [`PanelDesc::namespace`](crate::PanelDesc::namespace), which
    /// places nothing here and is kept only so that `set_panel` refuses a
    /// change to it as every backend does. Empty for every other window.
    pub(in super::super) panel_namespace: String,
    /// Whether [`WindowDesc::transparent`] was set: created with
    /// `WS_EX_NOREDIRECTIONBITMAP`, and so what
    /// [`SurfaceTarget::Win32`]'s `transparent` reports.
    pub(in super::super) transparent: bool,
    /// What a popup was created with, or last repositioned to: its input,
    /// which decides how it is shown and whether losing the keyboard
    /// dismisses it, and its parent, which destroys it when it goes. `None`
    /// for every other window. See [`popup`](super::super::popup).
    pub(in super::super) popup: Option<crate::PopupDesc>,
    /// What [`set_input_region`](Shell::set_input_region) last gave, kept to
    /// build the window region again against a new frame; `None` for the
    /// whole window.
    pub(super) input_region: Option<Vec<PhysicalRect>>,
    /// Whether the window carries [`WindowDesc::app_id`] as its AppUserModelID,
    /// which [`app_id::clear`](super::super::app_id::clear) must remove before the
    /// window is destroyed.
    pub(super) app_id: bool,
    /// The executable's icon at this window's DPI, set over the class's;
    /// `None` for a panel, a popup, and every window of an executable with no
    /// icon. Dropped, and its icons destroyed, after the window is.
    pub(in super::super) icons: Option<icon::Icons>,
}

impl WinWindow {
    /// The raw handle, for the many calls that need it.
    pub(in super::super) fn raw(&self) -> Handle {
        self.hwnd.as_ptr()
    }

    /// Whether this window asked for the cursor to be hidden.
    ///
    /// A window that has never asked is not asking for hidden — which is the
    /// difference between `None` and `Some(None)` and the reason the field is a
    /// nested `Option` rather than a flat one.
    pub(in super::super) fn cursor_hidden(&self) -> bool {
        self.cursor == Some(None)
    }
}
