//! Bound `wl_output` state, `xdg-output-v1` geometry, and monitor lookups.

use core::ptr;

#[cfg(doc)]
use crate::{
    DisplayMode,
    Shell,
};
use crate::{
    MonitorId,
    MonitorInfo,
    PhysicalRect,
    ShellEvent,
    WindowId,
};

use super::ffi::WlProxy;
use super::protocol::xdg_output::zxdg_output_manager_v1;
use super::{
    ObjectKind,
    WaylandShell,
};

/// A `wl_output` and what it has told us so far.
#[derive(Debug)]
pub(super) struct Output {
    pub(super) proxy: usize,
    /// The matching `zxdg_output_v1`, or null before the manager was bound.
    pub(super) xdg: *mut WlProxy,
    /// `wl_registry.global`'s name, for the matching `global_remove`.
    pub(super) global: u32,
    pub(super) id: MonitorId,
    pub(super) x: i32,
    pub(super) y: i32,
    pub(super) width: i32,
    pub(super) height: i32,
    pub(super) refresh_millihertz: u32,
    pub(super) scale: i32,
    /// `zxdg_output_v1.logical_position`, in the compositor's logical space.
    pub(super) logical_x: i32,
    pub(super) logical_y: i32,
    /// `zxdg_output_v1.logical_size`; zero until it arrives.
    pub(super) logical_width: i32,
    pub(super) logical_height: i32,
    /// `wl_output.name` once it arrives, else a `wl-output-N` placeholder.
    pub(super) name: String,
    /// `wl_output.name` itself, which [`name`](Self::name) cannot tell apart
    /// from its placeholder: `None` until the event arrives, and forever on a
    /// compositor older than `wl_output` version 4.
    pub(super) connector: Option<String>,
    /// Whether a `wl_output.done` has been seen, i.e. whether the fields above
    /// are a consistent snapshot rather than a half-applied update.
    pub(super) settled: bool,
}

impl Output {
    /// The output's true scale, which is not necessarily `wl_output.scale`.
    ///
    /// `wl_output.scale` is an **integer**, so a compositor running an output
    /// at 150 % reports `2` — it is defined as the buffer scale a client should
    /// use, not as the desktop's scale. `xdg_output`'s logical size is the same
    /// output measured in the desktop's own units, so the ratio between the
    /// mode and it is the real number. This is how a monitor at 1.5 stops
    /// claiming to be at 2.
    pub(super) fn scale_factor(&self) -> f64 {
        if self.logical_width > 0 && self.width > 0 {
            f64::from(self.width) / f64::from(self.logical_width)
        } else {
            f64::from(self.scale.max(1))
        }
    }

    #[expect(
        clippy::cast_possible_truncation,
        reason = "a desktop coordinate that overflows i32 after scaling would \
                  need a monitor layout billions of pixels wide; the clamp \
                  keeps it defined regardless"
    )]
    pub(super) fn info(&self, is_primary: bool) -> MonitorInfo {
        let width = self.width.max(0).unsigned_abs();
        let height = self.height.max(0).unsigned_abs();
        let scale = self.scale_factor();
        // Position from `xdg_output`, scaled back into this output's device
        // pixels so that it and the size below are in one unit.
        //
        // The honest caveat, which nothing may paper over: on a desktop whose
        // outputs have *different* scales there is no single device-pixel
        // coordinate space, and these rectangles will not tile. The compositor's
        // logical space is the only globally coherent one, and `PhysicalRect`
        // cannot express it. `ShellCaps::WINDOW_POSITION` stays clear, so
        // nothing is entitled to treat this as a desktop layout — it is good
        // enough to name a monitor and to tell a settings screen which one is
        // on the left.
        let (x, y) = if self.logical_width > 0 {
            let to_pixels = |value: i32| (f64::from(value) * scale).round();
            (
                to_pixels(self.logical_x).clamp(f64::from(i32::MIN), f64::from(i32::MAX)) as i32,
                to_pixels(self.logical_y).clamp(f64::from(i32::MIN), f64::from(i32::MAX)) as i32,
            )
        } else {
            // No `xdg_output`: `wl_output.geometry`'s position is logical while
            // the size is physical, so they only agree at scale 1. Kept as the
            // fallback because it is what the protocol guarantees.
            (self.x, self.y)
        };
        MonitorInfo {
            id: self.id,
            name: self.name.clone(),
            connector: self.connector.clone(),
            bounds: PhysicalRect::new(x, y, width, height),
            // Wayland has no work-area protocol at all. `MonitorInfo` documents
            // that a backend which cannot find out reports the full area.
            work_area: PhysicalRect::new(x, y, width, height),
            scale_factor: scale,
            refresh_millihertz: self.refresh_millihertz,
            is_primary,
        }
    }
}

impl WaylandShell {
    pub(super) fn output_mut(&mut self, proxy: usize) -> Option<&mut Output> {
        self.outputs.iter_mut().find(|output| output.proxy == proxy)
    }

    /// Creates a `zxdg_output_v1` for every output that has none.
    ///
    /// Called after each registry batch rather than inside
    /// [`bind_global`](Self::bind_global) because the order globals arrive in
    /// is the compositor's choice: `wl_output` can and does precede
    /// `zxdg_output_manager_v1`, and an output bound before the manager would
    /// otherwise never get its logical geometry.
    pub(super) fn ensure_xdg_outputs(&mut self) {
        if self.conn.xdg_output_manager.is_null() {
            return;
        }
        let manager = self.conn.xdg_output_manager;
        let pending: Vec<usize> = self
            .outputs
            .iter()
            .filter(|output| output.xdg.is_null())
            .map(|output| output.proxy)
            .collect();
        for proxy in pending {
            // SAFETY: the manager and the `wl_output` are both live on this
            // connection; `get_xdg_output` creates the add-on object.
            let xdg =
                unsafe { zxdg_output_manager_v1::get_xdg_output(manager, proxy as *mut WlProxy) };
            self.conn.watch(xdg, ObjectKind::XdgOutput);
            if let Some(output) = self.output_mut(proxy) {
                output.xdg = xdg;
            }
        }
    }

    /// Rebuilds [`monitors`](Shell::monitors) from the settled outputs.
    pub(super) fn republish_monitors(&mut self) {
        let monitors: Vec<MonitorInfo> = self
            .outputs
            .iter()
            .filter(|output| output.settled)
            .enumerate()
            // Wayland has no primary-output concept, so the first one seen is
            // the default, exactly as `MonitorInfo::is_primary` prescribes.
            .map(|(index, output)| output.info(index == 0))
            .collect();
        if monitors != self.monitors {
            for monitor in crate::monitor::queue_removed(&self.monitors, &monitors, &mut self.queue)
            {
                // The compositor sends a layer surface on a removed output its
                // own `closed`, usually first; this covers one that does not,
                // and `close_requested` makes the two one request.
                let panels: Vec<WindowId> = self
                    .windows
                    .iter()
                    .filter(|(_, window)| {
                        window.panel.as_ref().and_then(|panel| panel.desc().monitor)
                            == Some(monitor)
                    })
                    .map(|(handle, _)| handle.cast())
                    .collect();
                for panel in panels {
                    self.close_requested(panel);
                }
            }
            self.monitors = monitors;
            self.queue.push_back(ShellEvent::MonitorsChanged);
        }
    }

    pub(super) fn output_by_xdg(&mut self, xdg: usize) -> Option<&mut Output> {
        self.outputs
            .iter_mut()
            .find(|output| output.xdg as usize == xdg)
    }

    /// The monitor a surface is on, when there is exactly one answer.
    ///
    /// `entered` is a list of `wl_output` **proxies** — what
    /// `wl_surface.enter` carries — not indices into
    /// [`outputs`](Self::outputs).
    ///
    /// `None` when the surface is on no output (not mapped yet) or on more
    /// than one (straddling two displays): both are "the backend cannot say
    /// which", which is a different statement from a *request* that did not
    /// care. See [`DisplayMode::satisfied_by`].
    pub(super) fn monitor_of(&self, entered: &[usize]) -> Option<MonitorId> {
        let [only] = entered else {
            return None;
        };
        self.outputs
            .iter()
            .find(|output| output.proxy == *only)
            .map(|output| output.id)
    }

    pub(super) fn output_proxy_for(&self, monitor: Option<MonitorId>) -> *mut WlProxy {
        let Some(id) = monitor else {
            return ptr::null_mut();
        };
        self.outputs
            .iter()
            .find(|output| output.id == id)
            .map_or(ptr::null_mut(), |output| output.proxy as *mut WlProxy)
    }
}
