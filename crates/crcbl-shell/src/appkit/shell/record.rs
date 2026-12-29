//! Per-window state kept by [`AppKitShell`].

#[cfg(doc)]
use crcbl_core::SurfaceTarget;

use crate::{
    CursorIcon,
    DisplayMode,
    LogicalSize,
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
    Id,
    NSRect,
};
#[cfg(doc)]
use super::super::geometry;
use super::super::panel::Panel;
#[cfg(doc)]
use super::AppKitShell;

/// The windowed style mask and frame a borderless window will be restored to.
///
/// Captured on the way into [`DisplayMode::Borderless`] and applied verbatim on
/// the way out; see [`window`](super::super::window) for why there is no `WINDOWPLACEMENT` equivalent
/// to save.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in super::super) struct Saved {
    /// `styleMask` as it was.
    pub mask: usize,
    /// `frame` as it was, in AppKit points.
    pub frame: NSRect,
}

/// One window.
#[derive(Debug)]
pub(in super::super) struct AppWindow {
    /// The `NSWindow`. Owned: released by `destroy_window` or `Drop`.
    pub window: Id,
    /// The content view, owned by the window.
    pub view: Id,
    /// The `CAMetalLayer`, which is what [`SurfaceTarget::AppKit`] carries.
    /// Retained by this shell as well as by the view.
    pub layer: Id,
    /// The same pointer as the integer the raw queue matches on.
    pub key: usize,
    pub(super) title: String,
    /// The **windowed** size that was asked for. Kept because a window created
    /// borderless has no saved frame to be restored to, and
    /// [`apply_mode`](AppKitShell::apply_mode) has to build one.
    pub requested_size: LogicalSize,
    pub(super) requested_mode: DisplayMode,
    pub(super) requested_constraints: SizeConstraints,
    pub resizable: bool,
    /// `backingScaleFactor`. 1.0 or 2.0 and nothing between; see
    /// [`geometry::usable_scale`].
    pub scale: f64,
    pub(super) configuration: Option<WindowConfiguration>,
    /// The configuration AppKit has already told us about, waiting to be
    /// published on the next [`pump`](Shell::pump).
    ///
    /// The same shape as the X11 and Win32 backends', and for the same reason:
    /// the size is known synchronously, and the only thing making the caller
    /// wait is that [`WindowState::size`] is defined as `None` until a
    /// [`Resized`](ShellEvent::Resized) has been delivered.
    pub(super) pending: Option<WindowConfiguration>,
    /// The last configuration published, so that the notification storm of a
    /// live resize does not produce a run of identical
    /// [`Resized`](ShellEvent::Resized) events.
    pub(super) last_config: Option<WindowConfiguration>,
    /// The mode in effect. On AppKit this is whatever was last applied — there
    /// is no window manager to disagree — but the *screen* in it is read back
    /// rather than assumed.
    pub effective_mode: DisplayMode,
    pub saved: Option<Saved>,
    /// The cursor last asked for, `None` for "never asked" and `Some(None)` for
    /// "hide it". See [`set_cursor`](AppKitShell::set_cursor).
    pub(super) cursor: Option<Option<CursorIcon>>,
    /// The pointer mode in effect for this window.
    pub(in super::super) pointer_mode: PointerMode,
    /// Whether [`WindowDesc::accept_drops`] was set.
    ///
    /// The system enforces this already — an unregistered view receives no
    /// `NSDraggingDestination` message at all — so this is the second half of
    /// the gate rather than the whole of it, for the case the system cannot
    /// cover: registration is a property of the *view*, and anything else in
    /// the process could register ours. See [`view`](super::super::view).
    pub(in super::super) accept_drops: bool,
    /// Whether [`WindowDesc::transparent`] was set, and so whether the window
    /// and its layer were made non-opaque. Handed on in
    /// [`SurfaceTarget::AppKit`], so the presenter keeps the layer that way.
    pub(super) transparent: bool,
    pub(in super::super) focused: bool,
    pub(super) close_pending: bool,
    /// What a panel was created with, or last given by
    /// [`set_panel`](Shell::set_panel), so it can be placed again; `None` for
    /// every other window. See [`panel`](super::super::panel).
    pub(in super::super) panel: Option<Panel>,
    /// A panel's [`PanelDesc::namespace`](crate::PanelDesc::namespace), which
    /// places nothing here and is kept only so that `set_panel` refuses a
    /// change to it as every backend does. Empty for every other window.
    pub(in super::super) panel_namespace: String,
    /// What a popup was created with, or last repositioned to: its input,
    /// which decides how it is shown and whether losing the keyboard
    /// dismisses it, and its parent, which destroys it when it goes. `None`
    /// for every other window. See [`popup`](super::super::popup).
    pub(in super::super) popup: Option<crate::PopupDesc>,
}

impl AppWindow {
    /// Whether this window has asked for the cursor to be hidden.
    ///
    /// Distinct from "has never asked", which is why the field is a nested
    /// [`Option`]: a window that never called
    /// [`set_cursor`](Shell::set_cursor) wants the arrow, not nothing.
    pub(in super::super) fn cursor_hidden(&self) -> bool {
        self.cursor == Some(None)
    }
}
