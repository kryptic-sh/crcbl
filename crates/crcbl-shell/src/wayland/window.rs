//! `WlWindow` state, toplevel creation, and window teardown.

use core::ptr;
use std::sync::Arc;

#[cfg(any(doc, feature = "accesskit"))]
use crate::Shell;
use crate::{
    CursorIcon,
    DisplayMode,
    LogicalSize,
    PointerMode,
    ShellError,
    SizeConstraints,
    WindowConfiguration,
    WindowId,
};
#[cfg(doc)]
use crate::{
    ShellCaps,
    WindowDesc,
};

use super::configure::round_logical;
use super::constraints::constraint_destructor;
#[cfg(feature = "wayland-e2e")]
use super::e2e;
use super::ffi::WlProxy;
use super::protocol::fractional_scale::{
    wp_fractional_scale_manager_v1,
    wp_fractional_scale_v1,
};
use super::protocol::layer_shell::zwlr_layer_surface_v1;
use super::protocol::viewporter::{
    wp_viewport,
    wp_viewporter,
};
use super::protocol::wayland::{
    wl_region,
    wl_surface,
};
use super::protocol::xdg_decoration::zxdg_toplevel_decoration_v1;
use super::protocol::xdg_shell::{
    xdg_popup,
    xdg_surface,
    xdg_toplevel,
    xdg_wm_base,
};
use super::{
    ObjectKind,
    PointerFrame,
    WaylandShell,
    data,
    owed,
    present,
    text_input,
};

/// `wp_fractional_scale_v1` reports scale as a fraction of this.
const FRACTIONAL_SCALE_DENOMINATOR: f64 = 120.0;

/// State accumulated from an `xdg_toplevel.configure` that has not been
/// completed by an `xdg_surface.configure` yet.
#[derive(Clone, Debug, Default)]
pub(super) struct PendingConfigure {
    /// Logical size, or `None` when the compositor sent `0 × 0` — "you choose".
    pub(super) size: Option<LogicalSize>,
    pub(super) states: Vec<u32>,
}

/// One window and its surface stack: an `xdg_toplevel`, or a layer surface
/// for a panel.
///
/// The role objects of the other role are null, which every request on them
/// is guarded against: a request marshalled on a null proxy is a crash inside
/// libwayland.
#[derive(Debug)]
pub(super) struct WlWindow {
    pub(super) surface: *mut WlProxy,
    pub(super) xdg_surface: *mut WlProxy,
    pub(super) toplevel: *mut WlProxy,
    /// The `zwlr_layer_surface_v1` of a panel.
    pub(super) layer_surface: *mut WlProxy,
    /// The `xdg_popup` of a popup.
    pub(super) popup: *mut WlProxy,
    /// The window a popup belongs to, which destroys it when it goes.
    pub(super) parent: Option<WindowId>,
    /// Where a popup is placed against its anchor, kept so it can be placed
    /// again when it is repositioned.
    pub(super) placement: Option<crate::PopupPlacement>,
    /// What input a popup takes, which decides whether `Escape` dismisses it.
    pub(super) popup_input: Option<crate::PopupInput>,
    /// What a panel was created with, or last given by [`Shell::set_panel`];
    /// its monitor's removal asks it to close. `None` for every other window.
    pub(super) panel: Option<crate::role::KeptPanel>,
    pub(super) decoration: *mut WlProxy,
    pub(super) fractional_scale: *mut WlProxy,
    pub(super) viewport: *mut WlProxy,
    /// The `wl_callback` of a [`Shell::request_frame`] not yet answered, or
    /// null; see [`frame`](super::frame).
    pub(super) frame_callback: *mut WlProxy,
    /// What the window owes its next frames, shared with its
    /// [`Shell::present_hook`]; see [`present`] and [`owed`].
    pub(super) present: Arc<present::WlPresent>,
    pub(super) title: String,
    pub(super) requested_size: LogicalSize,
    pub(super) requested_mode: DisplayMode,
    pub(super) requested_constraints: SizeConstraints,
    /// [`WindowDesc::resizable`], kept because xdg-shell has no way to *ask*
    /// what it is: the flag is expressed as `min == max`, so every later
    /// `set_min_size`/`set_max_size` has to restate it. Without the field,
    /// `set_constraints` had to guess `true`, and a window created
    /// `resizable: false` became user-resizable the first time a caller touched
    /// its constraints — with no way back. The X11 backend keeps the same flag
    /// for the same reason.
    pub(super) resizable: bool,
    pub(super) configuration: Option<WindowConfiguration>,
    pub(super) pending: PendingConfigure,
    /// Outputs the surface is on, in `wl_surface.enter` order. Empty until the
    /// surface is mapped, which is why the first configure is always scale 1.
    pub(super) outputs: Vec<usize>,
    pub(super) scale: i32,
    /// `wp_fractional_scale_v1.preferred_scale`, in 1/120ths, once it arrives.
    pub(super) preferred_scale: Option<u32>,
    pub(super) pointer_mode: PointerMode,
    /// Live `zwp_locked_pointer_v1`/`zwp_confined_pointer_v1` objects as
    /// `(the wl_pointer they name, the constraint)`.
    ///
    /// Keyed by the pointer because a constraint is a per-`(surface, pointer)`
    /// object: when one seat unplugs its mouse, only *its* constraint may be
    /// torn down, and another seat's has to keep working.
    pub(super) constraints: Vec<(usize, *mut WlProxy)>,
    /// The cursor last asked for. The outer `Option` distinguishes "never set",
    /// where the compositor's default stands, from "set to hidden".
    pub(super) cursor: Option<Option<CursorIcon>>,
    /// [`WindowDesc::accept_drops`], which this backend enforces rather than
    /// records: a window that did not ask for drops answers
    /// `wl_data_offer.accept(null)` and never reads the dropped data.
    pub(super) accept_drops: bool,
    /// [`WindowDesc::transparent`], which [`surface_target`](Shell::surface_target)
    /// hands on. Nothing here changes for it: the compositor blends by the
    /// buffer's alpha either way, so the swapchain's alpha is the whole of it.
    pub(super) transparent: bool,
    /// What a text field in the window asked of the input method; see
    /// [`text_input`].
    pub(super) text_input: text_input::Field,
    pub(super) focused: bool,
    pub(super) visible: bool,
    pub(super) close_pending: bool,
}

impl WlWindow {
    /// The logical size to use when the compositor declines to pick one.
    pub(super) fn logical_size(&self) -> LogicalSize {
        self.pending.size.unwrap_or_else(|| {
            self.configuration.map_or(self.requested_size, |config| {
                LogicalSize::new(
                    f64::from(config.size.width) / config.scale_factor,
                    f64::from(config.size.height) / config.scale_factor,
                )
            })
        })
    }

    /// For a request the shell would commit at once that owes nothing to a
    /// frame: what a given-up window still owed, to send ahead of it (see
    /// [`present::Shared::settle_given_up`]), and whether to commit now. Not
    /// while a frame owes the window a new size: the commit could carry what
    /// a failed present left on the wire onto the old buffer, and the
    /// request's state rides that frame's commit instead.
    pub(super) fn settle_for_commit(&self) -> (Option<owed::Batch<present::Region>>, bool) {
        let mut shared = self.present.lock();
        let settled = shared.settle_given_up();
        let waits = shared.presenting() && shared.owed.resizing();
        (settled, !waits)
    }

    /// The proxies [`present::send`] sends a batch on.
    pub(super) const fn proxies(&self) -> present::Proxies {
        present::Proxies {
            surface: self.surface,
            xdg_surface: self.xdg_surface,
            layer_surface: self.layer_surface,
            viewport: self.viewport,
        }
    }

    /// Device pixels per logical unit for this window.
    ///
    /// `fractional-scale-v1` when the compositor offered it, and the integer
    /// `wl_surface.enter` scale otherwise. The two are mutually exclusive by
    /// protocol: a surface using a `wp_viewport` to express its size must not
    /// also set a buffer scale.
    ///
    /// **A fractionally scaled window ignores the integer scale while its
    /// `preferred_scale` is on the way.** `wl_output.scale` and
    /// `wl_surface.enter` arrive first, so following them meant a swapchain at
    /// the rounded-up integer scale, rebuilt again a moment later at the real
    /// one (Hyprland at 1.5: 1x, then 2x, then 1.5x).
    pub(super) fn scale_factor(&self) -> f64 {
        match self.preferred_scale {
            Some(scale) if scale > 0 => f64::from(scale) / FRACTIONAL_SCALE_DENOMINATOR,
            None if self.is_fractional() => 1.0,
            _ => f64::from(self.scale.max(1)),
        }
    }

    /// Whether the compositor scales this window through `fractional-scale-v1`
    /// and a `wp_viewport`, which takes the place of `set_buffer_scale`.
    pub(super) fn is_fractional(&self) -> bool {
        !self.fractional_scale.is_null() && !self.viewport.is_null()
    }
}

/// A surface's `wp_fractional_scale_v1` and `wp_viewport`, each null where the
/// compositor offers no such global.
pub(super) struct ScaleObjects {
    pub(super) fractional_scale: *mut WlProxy,
    pub(super) viewport: *mut WlProxy,
}

impl WaylandShell {
    /// Makes the two objects that scale `surface` by a fraction, and watches
    /// them.
    ///
    /// For before the surface's initial commit: made after it, they would miss
    /// the first configure, which is the one a swapchain is built from.
    ///
    /// # Safety
    ///
    /// `surface` must be a live `wl_surface` on this connection that has
    /// neither object yet.
    pub(super) unsafe fn create_scale_objects(&mut self, surface: *mut WlProxy) -> ScaleObjects {
        // SAFETY: each manager is either null (checked inside the helper) or a
        // live global, and the caller guarantees `surface`.
        let (fractional_scale, viewport) = unsafe {
            (
                optional(self.conn.fractional_scale_manager, |manager| {
                    wp_fractional_scale_manager_v1::get_fractional_scale(manager, surface)
                }),
                optional(self.conn.viewporter, |manager| {
                    wp_viewporter::get_viewport(manager, surface)
                }),
            )
        };
        self.conn
            .watch(fractional_scale, ObjectKind::FractionalScale);
        // `wp_viewport` has no events.
        self.conn.watch(viewport, ObjectKind::Ignored);
        ScaleObjects {
            fractional_scale,
            viewport,
        }
    }

    /// What every new window gets once it is in the table: its AT-SPI
    /// adapter, behind the `accesskit` feature.
    pub(super) fn opened(&mut self, window: WindowId) {
        #[cfg(feature = "accesskit")]
        {
            let waker = self.waker();
            self.access.open(window, waker);
        }
        #[cfg(not(feature = "accesskit"))]
        let _ = window;
    }

    /// Tears one window's objects down, innermost first.
    pub(super) fn destroy_objects(&mut self, id: WindowId, window: &WlWindow) {
        // First, so no hook sends on a proxy released below.
        retire_present(window);
        #[cfg(feature = "wayland-e2e")]
        e2e::forget(window.surface, id);
        for (_, proxy) in &window.constraints {
            // SAFETY: each is a live constraint object; see `rebuild_constraint`.
            unsafe { self.conn.release(*proxy, constraint_destructor()) };
        }
        // SAFETY: each proxy is live and each destructor is its own interface's.
        unsafe {
            self.conn
                .release(window.decoration, zxdg_toplevel_decoration_v1::destroy);
            self.conn
                .release(window.fractional_scale, wp_fractional_scale_v1::destroy);
            self.conn.release(window.viewport, wp_viewport::destroy);
        }
        // An unanswered frame request goes with its window, and is never
        // answered: the seam promises no `FrameReady` for a destroyed window.
        // `wl_callback` has no destructor request, so this is client-side.
        self.conn.destroy(window.frame_callback);
        // Protocol destructors, not client-side frees: a `wl_surface` the
        // compositor was never told about stays on screen, with its last
        // buffer, until the connection closes. Order matters: the role object
        // before `xdg_surface` before `wl_surface`. Destroying a `wl_surface`
        // that still has a role object is a protocol error and disconnects the
        // client, and so is destroying an `xdg_toplevel` before its decoration,
        // which went above.
        // SAFETY: each proxy is null or live, and each destructor is its own
        // interface's.
        unsafe {
            self.conn
                .release(window.layer_surface, zwlr_layer_surface_v1::destroy);
            self.conn.release(window.popup, xdg_popup::destroy);
            self.conn.release(window.toplevel, xdg_toplevel::destroy);
            self.conn.release(window.xdg_surface, xdg_surface::destroy);
            self.conn.release(window.surface, wl_surface::destroy);
        }
        // A seat pointing at a window that no longer exists would keep
        // reporting motion into a stale handle. Only *this* window's focus is
        // cleared: destroying one window must not make a seat forget that it is
        // pointing at another.
        // A transfer whose answer names a window that no longer exists would
        // deliver an event with a stale handle, which the seam forbids. The
        // descriptors close with the transfer, and a drop's offer — which
        // nothing else owns once the drag became a transfer — is destroyed
        // rather than leaked.
        let doomed: Vec<usize> = self
            .transfers
            .iter()
            .filter(|transfer| transfer.delivery.window() == id)
            .filter_map(|transfer| transfer.delivery.drop_offer())
            .collect();
        self.transfers
            .retain(|transfer| transfer.delivery.window() != id);
        for offer in doomed {
            self.destroy_offer(&data::Offer::new(offer as *mut WlProxy));
        }
        let drags: Vec<data::Offer> = self
            .seats
            .iter_mut()
            .filter_map(|seat| {
                let device = seat.data.as_mut()?;
                let over_this_window = device
                    .drag
                    .as_ref()
                    .is_some_and(|drag| drag.window == Some(id));
                over_this_window.then(|| device.drag.take()).flatten()
            })
            .map(|drag| drag.offer)
            .collect();
        for offer in &drags {
            self.destroy_offer(offer);
        }
        for seat in &mut self.seats {
            if seat.pointer_focus == Some(id) {
                seat.pointer_focus = None;
                seat.frame = PointerFrame::default();
            }
            if seat.keyboard_focus == Some(id) {
                seat.keyboard_focus = None;
                seat.held.clear();
            }
            if seat.repeat.key.is_some_and(|key| key.window == id) {
                seat.repeat.key = None;
            }
        }
        self.forget_text_input_focus(id);
        self.conn.flush();
    }

    /// The `wl_output` proxy for a monitor, or null for "the compositor
    /// chooses".
    ///
    /// Null is not a fallback: `xdg_toplevel.set_fullscreen` takes a nullable
    /// output *by design*, and `DisplayMode::Borderless { monitor: None }`
    /// exists because that is the only thing a Wayland client can reliably ask
    /// for.
    /// Gives `surface` the `xdg_surface` and `xdg_toplevel` of an
    /// application window.
    ///
    /// # Safety
    ///
    /// `wm_base` must be live, and `surface` live with no role.
    pub(super) unsafe fn create_toplevel(
        &mut self,
        surface: *mut WlProxy,
    ) -> Result<(*mut WlProxy, *mut WlProxy), ShellError> {
        // SAFETY: the caller guarantees both proxies; each request creates the
        // next object in the stack, and each is checked before use.
        unsafe {
            let xdg = xdg_wm_base::get_xdg_surface(self.conn.wm_base, surface);
            if xdg.is_null() {
                return Err(ShellError::WindowCreation(
                    "xdg_wm_base.get_xdg_surface failed".to_string(),
                ));
            }
            let toplevel = xdg_surface::get_toplevel(xdg);
            if toplevel.is_null() {
                self.conn.release(xdg, xdg_surface::destroy);
                return Err(ShellError::WindowCreation(
                    "xdg_surface.get_toplevel failed".to_string(),
                ));
            }
            Ok((xdg, toplevel))
        }
    }
}

/// Ends a window's hooks before its objects go, and frees the input region it
/// still owed.
pub(super) fn retire_present(window: &WlWindow) {
    if let Some(present::Region(region)) = window.present.retire().input_region
        && !region.is_null()
    {
        // SAFETY: a region `set_input_region` made on this connection and
        // nothing else holds, now that the hooks are retired.
        unsafe { wl_region::destroy(region) };
    }
}

/// Creates an add-on object, or nothing if the manager global was never bound.
///
/// # Safety
///
/// `manager` must be null or a live global, and `create` must marshal a request
/// on it.
pub(super) unsafe fn optional(
    manager: *mut WlProxy,
    create: impl FnOnce(*mut WlProxy) -> *mut WlProxy,
) -> *mut WlProxy {
    if manager.is_null() {
        return ptr::null_mut();
    }
    create(manager)
}

/// Sends `set_min_size`/`set_max_size` for a constraint set.
///
/// Wayland has **no aspect hint**, which is why the backend does not set
/// [`ShellCaps::ASPECT_HINT_HONORED`] and why the renderer letterboxes instead.
/// `resizable: false` becomes min == max, which is the only way to say it.
///
/// # Safety
///
/// `toplevel` must be a live `xdg_toplevel`.
pub(super) unsafe fn apply_constraints(
    toplevel: *mut WlProxy,
    constraints: SizeConstraints,
    resizable: bool,
    requested: LogicalSize,
) {
    // xdg-shell takes these in logical units, and zero means "no limit".
    let to_pair = |size: Option<LogicalSize>| {
        size.map_or((0, 0), |size| {
            (round_logical(size.width), round_logical(size.height))
        })
    };
    let (min, max) = if resizable {
        (to_pair(constraints.min), to_pair(constraints.max))
    } else {
        let fixed = to_pair(Some(requested));
        (fixed, fixed)
    };
    // SAFETY: the caller guarantees `toplevel` is live; both requests take two
    // plain integers.
    unsafe {
        xdg_toplevel::set_min_size(toplevel, min.0, min.1);
        xdg_toplevel::set_max_size(toplevel, max.0, max.1);
    }
}
