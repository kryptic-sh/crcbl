//! Per-seat Wayland device state and accumulated pointer frames.

use crcbl_core::KeyCode;
use crcbl_core::input::{
    DeviceId,
    Modifiers,
    ScrollDelta,
};

#[cfg(doc)]
use crate::ShellEvent;
use crate::{
    PhysicalPoint,
    WindowId,
};

#[cfg(doc)]
use super::cursor_shape;
use super::ffi::WlProxy;
use super::protocol::wayland::wl_pointer;
use super::{
    Repeat,
    data,
    text_input,
    xkb,
};

/// One `wl_seat` and the devices it currently has.
///
/// # One [`DeviceId`] per seat, not per physical device
///
/// The input design wants per-device ids so that local multiplayer can
/// assign devices to players later. On Wayland the *seat* is that unit and
/// there is no finer one: libinput merges every physical keyboard on a seat
/// into one `wl_keyboard` and every mouse into one `wl_pointer`, and the
/// protocol exposes no device list at all. Reporting a made-up id per physical
/// device would be a fiction; reporting the seat is the true grouping, and a
/// multi-seat session — which is exactly how Linux does local multiplayer —
/// produces exactly the distinct ids that layer needs.
pub(super) struct Seat {
    pub(super) proxy: *mut WlProxy,
    pub(super) global: u32,
    pub(super) device: DeviceId,
    pub(super) capabilities: u32,
    pub(super) pointer: *mut WlProxy,
    pub(super) keyboard: *mut WlProxy,
    pub(super) relative_pointer: *mut WlProxy,
    /// This pointer's `wp_cursor_shape_device_v1`, once the manager global
    /// exists; see [`cursor_shape`].
    pub(super) cursor_shape: *mut WlProxy,
    /// This seat's `wl_data_device`, once the manager global exists.
    ///
    /// One per seat, not one per shell: the clipboard *is* a seat's, and a
    /// multi-seat session has as many independent clipboards as it has seats.
    pub(super) data: Option<data::Device>,
    /// The serial of the last `wl_pointer.enter`, which `set_cursor` and
    /// `set_shape` both have to quote.
    pub(super) enter_serial: u32,
    /// The serial of the most recent input event of **any** kind on this seat.
    ///
    /// `wl_data_device.set_selection` takes "the serial of the event that
    /// triggered this request", and a compositor is entitled to check it —
    /// wlroots compares it against the serial of the selection currently in
    /// effect and drops a request that looks older, so a backend that passed
    /// zero would have its clipboard writes silently ignored. Tracking every
    /// serial the seat delivers is what makes "the user pressed Ctrl+C, so this
    /// copy is current" expressible from a seam that has no serials in it.
    pub(super) last_serial: u32,
    /// The serial of the last pointer **press**, which is the implicit grab a
    /// `wl_data_device.start_drag` has to name. Distinct from
    /// [`last_serial`](Self::last_serial) because any later event would
    /// invalidate the grab.
    pub(super) press_serial: u32,
    pub(super) pointer_focus: Option<WindowId>,
    /// Last known position, in the focused window's device pixels.
    pub(super) pointer_position: PhysicalPoint,
    pub(super) frame: PointerFrame,
    pub(super) keyboard_focus: Option<WindowId>,
    pub(super) keymap: Option<xkb::Keymap>,
    pub(super) modifiers: Modifiers,
    /// Held keys, for the degraded modifier path only; see [`xkb`].
    pub(super) held: Vec<KeyCode>,
    pub(super) repeat: Repeat,
    /// This seat's `zwp_text_input_v3`, once the manager global exists.
    pub(super) text_input: Option<text_input::TextInput>,
}

impl core::fmt::Debug for Seat {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Seat")
            .field("device", &self.device)
            .field("capabilities", &self.capabilities)
            .field("keymap", &self.keymap.is_some())
            .field("data_device", &self.data.is_some())
            .finish()
    }
}

/// Everything a `wl_pointer` said between two `wl_pointer.frame`s.
///
/// The protocol groups pointer events into frames precisely so a client does
/// not treat one physical movement as several logical ones: a diagonal move
/// arrives as one `motion`, a wheel click as an `axis` plus an `axis_value120`
/// plus an `axis_source`, and a locked pointer's motion arrives on a *different
/// object* (`zwp_relative_pointer_v1`) inside the same frame. Accumulating and
/// emitting once per frame is what turns that into one
/// [`ShellEvent::PointerMotion`] and one [`ShellEvent::Wheel`].
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct PointerFrame {
    /// Compositor milliseconds, from whichever event carried one.
    pub(super) time: u32,
    /// Surface-local position, in logical units.
    pub(super) motion: Option<(f64, f64)>,
    /// Unaccelerated relative motion, in the device's own units.
    pub(super) raw: Option<(f64, f64)>,
    /// `CLOCK_MONOTONIC` microseconds from `relative_motion`, which is the more
    /// precise of the two clocks a motion can arrive on.
    pub(super) raw_micros: Option<u64>,
    /// `[vertical, horizontal]`, in 1/120ths of a detent.
    pub(super) value120: [f64; 2],
    /// `[vertical, horizontal]`, in whole detents (`wl_pointer` 5 to 7).
    pub(super) discrete: [f64; 2],
    /// `[vertical, horizontal]`, in surface-local units.
    pub(super) continuous: [f64; 2],
    pub(super) axis_source: Option<u32>,
    pub(super) has_axis: bool,
}

impl PointerFrame {
    pub(super) fn is_empty(&self) -> bool {
        self.motion.is_none() && self.raw.is_none() && !self.has_axis
    }

    /// The scroll this frame describes, or `None` when it describes none.
    ///
    /// # Detents versus pixels
    ///
    /// [`ScrollDelta`] refuses to collapse the two, and this is where the
    /// distinction is made. A notched wheel reports `axis_value120` (or
    /// `axis_discrete` before version 8) *in addition to* a continuous `axis`
    /// value, so preferring the discrete number is what stops a wheel click
    /// being reported as "15 pixels" — a number the compositor made up from its
    /// own scroll-speed setting. A touchpad reports only `axis`, and gets
    /// pixels, which is the truth about a touchpad.
    ///
    /// # Sign
    ///
    /// Wayland's vertical axis is positive **downwards** (content moves up as
    /// the value grows) and its horizontal axis positive rightwards.
    /// [`ScrollDelta`] documents positive `y` as "scrolls the content up (away
    /// from the user)", the convention every other platform uses, so both axes
    /// are negated here — once, in one place.
    pub(super) fn scroll(&self, scale: f64) -> Option<ScrollDelta> {
        if !self.has_axis {
            return None;
        }
        let detents = |raw: [f64; 2], divisor: f64| ScrollDelta::Lines {
            #[expect(
                clippy::cast_possible_truncation,
                reason = "ScrollDelta::Lines is f32 by seam definition; a detent \
                          count is a small integer"
            )]
            x: (-raw[1] / divisor) as f32,
            #[expect(clippy::cast_possible_truncation, reason = "as above")]
            y: (-raw[0] / divisor) as f32,
        };
        if self.value120 != [0.0, 0.0] {
            return Some(detents(self.value120, 120.0));
        }
        if self.discrete != [0.0, 0.0] {
            return Some(detents(self.discrete, 1.0));
        }
        if self.continuous != [0.0, 0.0] {
            return Some(ScrollDelta::Pixels {
                x: -self.continuous[1] * scale,
                y: -self.continuous[0] * scale,
            });
        }
        // An `axis_stop`, or a frame whose only axis content was a zero. The
        // seam's `ScrollDelta::is_zero` exists for consumers that want these;
        // producing one here would mean a `Wheel` event per kinetic-scroll
        // teardown, which is noise.
        None
    }
}

/// `wl_pointer.axis`'s enum as an index into a `[vertical, horizontal]` pair.
pub(super) const fn axis_slot(axis: u32) -> Option<usize> {
    match axis {
        wl_pointer::axis::VERTICAL_SCROLL => Some(0),
        wl_pointer::axis::HORIZONTAL_SCROLL => Some(1),
        _ => None,
    }
}
