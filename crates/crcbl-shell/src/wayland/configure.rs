//! Configure handling, output scale updates, and viewport sizing.

use std::sync::Arc;

use crate::{
    DisplayMode,
    LogicalSize,
    ShellEvent,
    WindowConfiguration,
    WindowId,
};
#[cfg(doc)]
use crate::{
    ShellCaps,
    WindowState,
};

#[cfg(feature = "wayland-e2e")]
use super::e2e;
use super::ffi::WlProxy;
use super::protocol::viewporter::wp_viewport;
use super::protocol::wayland::wl_surface;
use super::protocol::xdg_decoration::zxdg_toplevel_decoration_v1;
use super::protocol::xdg_shell::xdg_toplevel;
use super::{
    WaylandShell,
    owed,
    present,
};

impl WaylandShell {
    pub(super) fn surface_output_changed(&mut self, surface: usize, output: usize, entered: bool) {
        let Some(id) = self.window_by_proxy(surface, |w| w.surface as usize) else {
            return;
        };
        // The scale of an output the surface is on, resolved before the
        // borrow of the window.
        let scales: Vec<(usize, i32)> = self
            .outputs
            .iter()
            .map(|output| (output.proxy, output.scale))
            .collect();
        let Ok(window) = self.window_mut(id) else {
            return;
        };
        if entered {
            if !window.outputs.contains(&output) {
                window.outputs.push(output);
            }
        } else {
            window.outputs.retain(|candidate| *candidate != output);
        }
        // **A surface can change output without being reconfigured.** A window
        // fullscreened onto another monitor is configured at the new size
        // first; the `wl_surface.enter` for the monitor it landed on arrives
        // afterwards, and no further configure follows it. So the effective
        // mode's monitor is refreshed here as well as in `apply_configure`, or
        // it would be whatever the surface was on at the last configure —
        // which for the move that matters is the monitor it came *from*.
        let entered = window.outputs.clone();
        let monitor = self.monitor_of(&entered);
        if let Ok(window) = self.window_mut(id)
            && let Some(config) = window.configuration.as_mut()
            && config.mode.is_borderless()
        {
            config.mode = DisplayMode::Borderless { monitor };
        }
        let Ok(window) = self.window_mut(id) else {
            return;
        };
        // Without `fractional-scale-v1` the only correct integer scale for a
        // surface spanning several outputs is the largest of them: anything
        // smaller is visibly blurry on the sharpest one.
        let scale = window
            .outputs
            .iter()
            .filter_map(|proxy| {
                scales
                    .iter()
                    .find(|(candidate, _)| candidate == proxy)
                    .map(|(_, scale)| *scale)
            })
            .max()
            .unwrap_or(1)
            .max(1);
        if scale == window.scale {
            return;
        }
        window.scale = scale;
        // `wl_surface.set_buffer_scale` and a `wp_viewport` destination are two
        // ways of saying the same thing, and the viewporter protocol forbids
        // using both. When the compositor is driving the scale fractionally,
        // the viewport is the one in effect — from the start, not only once
        // `preferred_scale` has arrived: a buffer scale set before it stayed
        // set, and a strict compositor refuses a buffer whose size is not a
        // multiple of it, which an odd width at 1.5 is.
        //
        // A window presenting through its hook sends it with the frame drawn at
        // the new scale, which `rescale` owes it: sent now, the next commit —
        // perhaps a frame still at the old scale — would apply it to a buffer
        // of the old size, the wrong size on screen and, at an odd size, one a
        // strict compositor refuses.
        let mut buffer_scale = None;
        if !window.is_fractional() {
            let mut shared = window.present.lock();
            // What a given-up window owed goes first, its older buffer scale
            // among it, so the one set here is the one in effect. It is
            // committed with the next commit, which `rescale` below makes or
            // leaves to the window's next frame.
            let settled = shared.settle_given_up();
            let owe = window.configuration.is_some() && shared.presenting();
            drop(shared);
            // SAFETY: the window's own live proxies, on the shell's thread.
            unsafe { present::send_settled(&window.proxies(), settled) };
            if owe {
                buffer_scale = Some(scale);
            } else {
                window.present.lock().owed.scale_sent(scale);
                let surface_proxy = window.surface;
                // SAFETY: the surface is live and `set_buffer_scale` takes one
                // int.
                unsafe { wl_surface::set_buffer_scale(surface_proxy, scale) };
            }
        }
        self.rescale(id, buffer_scale);
    }

    /// A `wp_fractional_scale_v1.preferred_scale`.
    pub(super) fn preferred_scale_changed(&mut self, object: usize, scale: u32) {
        let Some(id) = self.window_by_proxy(object, |w| w.fractional_scale as usize) else {
            return;
        };
        let Ok(window) = self.window_mut(id) else {
            return;
        };
        if window.preferred_scale == Some(scale) {
            return;
        }
        window.preferred_scale = Some(scale);
        self.rescale(id, None);
    }

    /// Republishes a window's configuration after its scale changed.
    ///
    /// `buffer_scale` is the integer scale [`surface_output_changed`] left for
    /// this to owe, which only a window presenting through its hook has.
    ///
    /// [`surface_output_changed`]: Self::surface_output_changed
    fn rescale(&mut self, id: WindowId, buffer_scale: Option<i32>) {
        let Ok(window) = self.window_mut(id) else {
            return;
        };
        let surface = window.surface;
        let Some(config) = window
            .configuration
            .filter(|config| (config.scale_factor - window.scale_factor()).abs() >= f64::EPSILON)
        else {
            // Not configured yet, where the scale folds into the first
            // configure rather than being announced on its own, or no change.
            // A buffer scale left for this goes now: nothing waits to carry it.
            // Reached with one when the compositor offers fractional scaling
            // but no viewporter: the factor follows `preferred_scale` there,
            // so an integer scale change alone does not move it.
            if let Some(scale) = buffer_scale {
                window.present.lock().owed.scale_sent(scale);
                // SAFETY: the surface is live and `set_buffer_scale` takes one
                // int.
                unsafe { wl_surface::set_buffer_scale(surface, scale) };
            }
            return;
        };
        let scale_factor = window.scale_factor();
        let present = Arc::clone(&window.present);
        let mut shared = present.lock();
        let settled = shared.settle_given_up();
        // A panel request waiting for its frame is the size the caller was
        // told, and stays it at the new scale.
        let logical = shared.owed.logical_for(window.logical_size());
        let size = logical.to_physical(scale_factor);
        window.configuration = Some(WindowConfiguration {
            size,
            scale_factor,
            mode: config.mode,
        });
        // Presenting through its hook on screen, the destination and the
        // buffer scale go with the frame drawn at the new scale, for
        // `apply_configure`'s reason; otherwise they go now, with whatever was
        // owed, and on screen the commit is left to the caller's next frame.
        let presenting = shared.presenting();
        let now = shared.owed.rescale(
            owed::Geometry { size, logical },
            buffer_scale,
            owed::WindowFacts {
                presenting,
                on_screen: !window.outputs.is_empty(),
                ..owed::WindowFacts::default()
            },
        );
        drop(shared);
        // SAFETY: the window's own live proxies, on the shell's thread; what
        // a given-up window owed goes ahead of what supersedes it, and rides
        // the same commit, or the window's next frame where this leaves it
        // to one.
        unsafe {
            present::send_settled(&window.proxies(), settled);
            if let Some(now) = now {
                present::send_now(&window.proxies(), now);
            }
        }
        self.queue.push_back(ShellEvent::ScaleFactorChanged {
            window: id,
            scale_factor,
            size,
        });
        self.conn.flush();
    }

    /// Completes a configure: acknowledge it, publish the new configuration,
    /// and commit.
    ///
    /// For either role. A layer surface has no states, so it is always
    /// [`DisplayMode::Windowed`], and its focus comes from `wl_keyboard`
    /// alone.
    ///
    /// **A configure that resizes a surface on screen is not committed here.**
    /// Its buffer is the old size, and a commit now would apply the new
    /// viewport destination to it, so the compositor would show the last frame
    /// squeezed or stretched into the new rectangle until a frame of that size
    /// arrived — lyr's shrinking menu, for up to 1.6 s on a nested Hyprland.
    /// For a window presenting through its hook, the acknowledgement and the
    /// destination are not even sent: they are owed to the frame drawn at the
    /// new size (see [`owed`]), so a frame still at the old size cannot carry
    /// them. For any other window they are sent and left uncommitted, for the
    /// caller's own next commit. A surface on no output has no buffer to
    /// distort, and a configure that fits the buffer on screen changes no
    /// geometry, so both are committed at once.
    pub(super) fn apply_configure(&mut self, id: WindowId, serial: u32) {
        // **Which monitor a fullscreen surface ended up on is observable, even
        // though asking for one is only a hint.** `wl_surface.enter` names the
        // outputs the surface is on, and a fullscreen surface is on exactly
        // one — so the *answer* can name a monitor where the *request* could
        // only suggest it. Without this a request for `Borderless { monitor:
        // Some(second) }` was answered `Borderless { monitor: None }` and
        // `mode_request_honoured` said no, for a window covering exactly the
        // monitor that was asked for.
        //
        // Exactly one, deliberately: a surface straddling two outputs has no
        // single answer, and `None` there means "the backend cannot say", which
        // is what it is. See `DisplayMode::satisfied_by` for how the two
        // meanings of `None` differ.
        let on = {
            let Ok(window) = self.window(id) else {
                return;
            };
            self.monitor_of(window.outputs.as_slice())
        };
        let Ok(window) = self.window_mut(id) else {
            return;
        };

        let fullscreen = window
            .pending
            .states
            .contains(&xdg_toplevel::state::FULLSCREEN);
        let mode = if fullscreen {
            DisplayMode::Borderless { monitor: on }
        } else {
            DisplayMode::Windowed
        };
        let scale_factor = window.scale_factor();
        let present = Arc::clone(&window.present);
        let mut shared = present.lock();
        let settled = shared.settle_given_up();
        let on_screen = !window.outputs.is_empty();
        let presenting = shared.presenting();
        // Constraints are hints the compositor may ignore, so they are applied
        // here too — the same thing `SizeConstraints::apply` does for
        // `HeadlessShell`, and the reason the seam has no "effective
        // constraints".
        let configured = window.logical_size();
        #[cfg(feature = "wayland-e2e")]
        e2e::record_configure(
            window.surface,
            window
                .requested_constraints
                .apply(configured.to_physical(scale_factor), scale_factor),
        );
        let logical = if presenting && on_screen {
            shared.owed.logical_for(configured)
        } else {
            configured
        };
        let size = window
            .requested_constraints
            .apply(logical.to_physical(scale_factor), scale_factor);
        let config = WindowConfiguration {
            size,
            scale_factor,
            mode,
        };
        let changed = window.configuration != Some(config);
        let scale_changed = window
            .configuration
            .is_some_and(|previous| previous.scale_factor != scale_factor);
        let resized = window
            .configuration
            .is_some_and(|previous| previous.size != size || previous.scale_factor != scale_factor);
        window.configuration = Some(config);
        // `xdg_toplevel.state.activated` is a focus signal a compositor sets
        // even before a `wl_seat` has a keyboard. Compare against the previous
        // value rather than emitting on every configure: a compositor restates
        // the full state set every time.
        let focused = window
            .pending
            .states
            .contains(&xdg_toplevel::state::ACTIVATED);
        let toplevel = window.toplevel;
        let proxies = window.proxies();

        // What this configure does on the wire: nothing yet, owed to the frame
        // at its size, or acknowledged now with everything older; see
        // `Owed::configure`.
        let now = shared.owed.configure(
            serial,
            owed::Geometry { size, logical },
            owed::WindowFacts {
                presenting,
                on_screen,
                scale_changed,
                resized,
            },
        );
        drop(shared);
        // SAFETY: the window's own live proxies, on the shell's thread; the
        // configure came from whichever of the two role objects is not null,
        // which is the one `send_now` acknowledges on. What a given-up window
        // owed goes ahead of this configure's acknowledgement, which a
        // given-up window always has, and rides its commit, or the window's
        // next frame where a resize on screen leaves the commit to one.
        unsafe { present::send_settled(&proxies, settled) };
        if let Some(now) = now {
            // SAFETY: as above.
            unsafe { present::send_now(&proxies, now) };
            self.conn.flush();
        }

        if changed {
            if scale_changed {
                self.queue.push_back(ShellEvent::ScaleFactorChanged {
                    window: id,
                    scale_factor,
                    size,
                });
            }
            self.queue.push_back(ShellEvent::Resized {
                window: id,
                size,
                scale_factor,
            });
        }
        // `activated` is a toplevel state. A layer surface or a popup has none,
        // and reading its empty set as "not activated" would undo the focus
        // its `wl_keyboard.enter` gave it on every configure.
        if !toplevel.is_null() {
            self.set_focus(id, focused);
        }
    }

    /// Sends what a window given up as presenting through its hook — called
    /// off the shell's thread, or with no hook left — still owed, committed;
    /// see [`present`].
    pub(super) fn settle_given_up_windows(&mut self) {
        let settled: Vec<*mut WlProxy> = self
            .windows
            .iter()
            .filter(|(_, window)| window.present.settle_given_up())
            .map(|(_, window)| window.surface)
            .collect();
        if settled.is_empty() {
            return;
        }
        for surface in settled {
            // SAFETY: the surface of a live window.
            unsafe { wl_surface::commit(surface) };
        }
        self.conn.flush();
    }

    /// Records the compositor's answer to our `set_mode(server_side)`.
    ///
    /// Deliberately **not** exposed as state on the seam.
    /// [`ShellCaps::SERVER_DECORATIONS`] is the portable question — "can this
    /// session have server-side decorations at all" — and it is latched from
    /// whether `zxdg_decoration_manager_v1` bound. The per-window answer is a
    /// Wayland-shaped detail with no equivalent anywhere else, and adding a
    /// `u32` from an unstable protocol to [`WindowState`] would put a platform
    /// type in the seam this crate exists to keep platform-free.
    ///
    /// What matters is that a compositor answering `client_side` is a *known*
    /// state rather than a surprise when the UI layer starts drawing at P1, so
    /// it is logged at warning level — the engine has no client-side
    /// decorations, so on such a compositor a window has no title bar and no
    /// resize grips, and somebody has to be told why.
    pub(super) fn decoration_configured(&mut self, decoration: usize, mode: u32) {
        let Some(window) = self.window_by_proxy(decoration, |state| state.decoration as usize)
        else {
            return;
        };
        if mode == zxdg_toplevel_decoration_v1::mode::SERVER_SIDE {
            crcbl_core::log::debug!("{window:?}: the compositor draws this window's decorations");
        } else {
            crcbl_core::log::warn!(
                "{window:?}: the compositor refused server-side decorations \
                 (xdg-decoration mode {mode}); this window has no title bar until \
                 the UI layer can draw one"
            );
        }
    }
}

/// A logical length as the whole number the protocols take: rounded, and
/// clamped into `0..=i32::MAX`, with a non-finite value read as zero.
#[expect(
    clippy::cast_possible_truncation,
    reason = "clamped into i32's range before the cast, and a NaN casts to 0"
)]
pub(super) fn round_logical(value: f64) -> i32 {
    value.round().clamp(0.0, f64::from(i32::MAX)) as i32
}

/// Sets a viewport's destination to a logical size, if there is a viewport.
///
/// # Safety
///
/// `viewport` must be null or a live `wp_viewport`.
pub(super) unsafe fn set_viewport(viewport: *mut WlProxy, logical: LogicalSize) {
    if viewport.is_null() {
        return;
    }
    // `wp_viewport` rejects a non-positive destination with `bad_value`, and a
    // window can legitimately be asked to be zero-sized before its first real
    // configure.
    let round = |value: f64| round_logical(value).max(1);
    // SAFETY: the caller guarantees the proxy is live; both arguments are
    // positive integers, which is what the protocol requires.
    unsafe { wp_viewport::set_destination(viewport, round(logical.width), round(logical.height)) };
}
