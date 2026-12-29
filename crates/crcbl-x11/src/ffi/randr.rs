//! RandR wire structures, events, C prototypes, and the `libxcb-randr` loader.

use core::ffi::{
    CStr,
    c_char,
    c_int,
    c_void,
};
use std::sync::OnceLock;

use super::{
    dlsym,
    last_dl_error,
    open_library,
};

// ---------------------------------------------------------------------------
// RandR
// ---------------------------------------------------------------------------

/// `xcb_randr_query_version_reply_t`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct RandrQueryVersionReply {
    /// `1` for a reply.
    pub response_type: u8,
    /// Padding.
    pub pad0: u8,
    /// Sequence number.
    pub sequence: u16,
    /// Extra length.
    pub length: u32,
    /// Major version the server settled on.
    pub major_version: u32,
    /// Minor version the server settled on.
    pub minor_version: u32,
}

/// `xcb_randr_get_screen_resources_current_reply_t`, and
/// `xcb_randr_get_screen_resources_reply_t`, the probing request's, which has
/// the same layout field for field.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct RandrScreenResourcesReply {
    /// `1` for a reply.
    pub response_type: u8,
    /// Padding.
    pub pad0: u8,
    /// Sequence number.
    pub sequence: u16,
    /// Extra length.
    pub length: u32,
    /// Timestamp of the configuration.
    pub timestamp: u32,
    /// Timestamp of the last configuration change.
    pub config_timestamp: u32,
    /// Number of CRTCs in the reply.
    pub num_crtcs: u16,
    /// Number of outputs in the reply.
    pub num_outputs: u16,
    /// Number of mode descriptors.
    pub num_modes: u16,
    /// Total bytes of mode-name text.
    pub names_len: u16,
    /// Padding.
    pub pad1: [u8; 8],
}

/// `xcb_randr_mode_info_t` — one video mode.
///
/// The refresh rate is not in it: it is `dot_clock / (htotal * vtotal)`, which
/// is where 59.94 Hz comes from and why `crcbl-shell`'s
/// `MonitorInfo::refresh_millihertz` is millihertz.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct RandrModeInfo {
    /// Mode id, as referenced by a CRTC.
    pub id: u32,
    /// Visible width.
    pub width: u16,
    /// Visible height.
    pub height: u16,
    /// Pixel clock in Hz.
    pub dot_clock: u32,
    /// Horizontal sync start.
    pub hsync_start: u16,
    /// Horizontal sync end.
    pub hsync_end: u16,
    /// Horizontal total.
    pub htotal: u16,
    /// Horizontal skew.
    pub hskew: u16,
    /// Vertical sync start.
    pub vsync_start: u16,
    /// Vertical sync end.
    pub vsync_end: u16,
    /// Vertical total.
    pub vtotal: u16,
    /// Length of the mode's name.
    pub name_len: u16,
    /// Mode flags — interlace, doublescan.
    pub mode_flags: u32,
}

/// `xcb_randr_get_crtc_info_reply_t`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct RandrCrtcInfoReply {
    /// `1` for a reply.
    pub response_type: u8,
    /// Configuration status.
    pub status: u8,
    /// Sequence number.
    pub sequence: u16,
    /// Extra length.
    pub length: u32,
    /// Timestamp.
    pub timestamp: u32,
    /// X in the screen's coordinate space.
    pub x: i16,
    /// Y in the screen's coordinate space.
    pub y: i16,
    /// Width in pixels.
    pub width: u16,
    /// Height in pixels.
    pub height: u16,
    /// The mode this CRTC is driving. `0` means the CRTC is disabled.
    pub mode: u32,
    /// Rotation.
    pub rotation: u16,
    /// Rotations this CRTC can do.
    pub rotations: u16,
    /// Number of outputs driven by this CRTC.
    pub num_outputs: u16,
    /// Number of outputs that *could* be driven by it.
    pub num_possible_outputs: u16,
}

/// `xcb_randr_get_output_info_reply_t`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct RandrOutputInfoReply {
    /// `1` for a reply.
    pub response_type: u8,
    /// Configuration status.
    pub status: u8,
    /// Sequence number.
    pub sequence: u16,
    /// Extra length.
    pub length: u32,
    /// Timestamp.
    pub timestamp: u32,
    /// The CRTC this output is on, or `0`.
    pub crtc: u32,
    /// Physical width in millimetres — the only real DPI source X11 has.
    pub mm_width: u32,
    /// Physical height in millimetres.
    pub mm_height: u32,
    /// Connection state: `0` connected, `1` disconnected, `2` unknown.
    pub connection: u8,
    /// Subpixel order.
    pub subpixel_order: u8,
    /// Number of CRTCs this output could be on.
    pub num_crtcs: u16,
    /// Number of modes.
    pub num_modes: u16,
    /// Number of preferred modes.
    pub num_preferred: u16,
    /// Number of clones.
    pub num_clones: u16,
    /// Length of the output's name.
    pub name_len: u16,
}

/// `xcb_randr_get_output_primary_reply_t`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct RandrOutputPrimaryReply {
    /// `1` for a reply.
    pub response_type: u8,
    /// Padding.
    pub pad0: u8,
    /// Sequence number.
    pub sequence: u16,
    /// Extra length.
    pub length: u32,
    /// The primary output, or `0` if none is set.
    pub output: u32,
}

/// `xcb_randr_get_screen_size_range_reply_t`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct RandrScreenSizeRangeReply {
    /// `1` for a reply.
    pub response_type: u8,
    /// Padding.
    pub pad0: u8,
    /// Sequence number.
    pub sequence: u16,
    /// Extra length.
    pub length: u32,
    /// Smallest screen width the server accepts, in pixels.
    pub min_width: u16,
    /// Smallest screen height.
    pub min_height: u16,
    /// Largest screen width — the framebuffer the driver can allocate.
    pub max_width: u16,
    /// Largest screen height.
    pub max_height: u16,
    /// Padding.
    pub pad1: [u8; 16],
}

/// `xcb_randr_get_monitors_reply_t`. The monitors follow it, each a
/// [`RandrMonitorInfo`] trailed by its outputs.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct RandrGetMonitorsReply {
    /// `1` for a reply.
    pub response_type: u8,
    /// Padding.
    pub pad0: u8,
    /// Sequence number.
    pub sequence: u16,
    /// Extra length.
    pub length: u32,
    /// Timestamp of the configuration.
    pub timestamp: u32,
    /// How many monitors follow.
    pub n_monitors: u32,
    /// How many outputs the monitors name between them.
    pub n_outputs: u32,
    /// Padding.
    pub pad1: [u8; 12],
}

/// `xcb_randr_monitor_info_t`: one monitor, followed by `n_output` output ids.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct RandrMonitorInfo {
    /// The monitor's name, as an atom.
    pub name: u32,
    /// Whether it is the primary monitor.
    pub primary: u8,
    /// Whether the server made it from a CRTC rather than a client defining it.
    pub automatic: u8,
    /// How many output ids follow.
    pub n_output: u16,
    /// Left edge in the screen.
    pub x: i16,
    /// Top edge.
    pub y: i16,
    /// Width in pixels.
    pub width: u16,
    /// Height in pixels.
    pub height: u16,
    /// Physical width in millimetres.
    pub width_in_millimeters: u32,
    /// Physical height in millimetres.
    pub height_in_millimeters: u32,
}

/// `xcb_randr_monitor_info_iterator_t`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct RandrMonitorInfoIterator {
    /// The monitor this iterator is on.
    pub data: *mut RandrMonitorInfo,
    /// How many remain after this one.
    pub rem: c_int,
    /// Byte index into the reply.
    pub index: c_int,
}

/// `xcb_randr_get_crtc_gamma_size_reply_t`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct RandrCrtcGammaSizeReply {
    /// `1` for a reply.
    pub response_type: u8,
    /// Padding.
    pub pad0: u8,
    /// Sequence number.
    pub sequence: u16,
    /// Extra length.
    pub length: u32,
    /// Entries in each of the CRTC's red, green and blue ramps.
    pub size: u16,
    /// Padding.
    pub pad1: [u8; 22],
}

/// `xcb_randr_get_panning_reply_t`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct RandrGetPanningReply {
    /// `1` for a reply.
    pub response_type: u8,
    /// Configuration status.
    pub status: u8,
    /// Sequence number.
    pub sequence: u16,
    /// Extra length.
    pub length: u32,
    /// Timestamp of the panning configuration.
    pub timestamp: u32,
    /// Left edge of the panning area.
    pub left: u16,
    /// Top edge of the panning area.
    pub top: u16,
    /// Width of the panning area; `0` means panning is off.
    pub width: u16,
    /// Height of the panning area.
    pub height: u16,
    /// Left edge of the area the pointer is tracked in.
    pub track_left: u16,
    /// Top edge of the tracking area.
    pub track_top: u16,
    /// Width of the tracking area.
    pub track_width: u16,
    /// Height of the tracking area.
    pub track_height: u16,
    /// Distance from the left edge at which panning starts.
    pub border_left: i16,
    /// Distance from the top edge.
    pub border_top: i16,
    /// Distance from the right edge.
    pub border_right: i16,
    /// Distance from the bottom edge.
    pub border_bottom: i16,
}

/// `xcb_randr_set_panning_reply_t`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct RandrSetPanningReply {
    /// `1` for a reply.
    pub response_type: u8,
    /// `xcb_randr_set_config_t`.
    pub status: u8,
    /// Sequence number.
    pub sequence: u16,
    /// Extra length.
    pub length: u32,
    /// Timestamp of the new panning configuration.
    pub timestamp: u32,
}

/// `xcb_render_transform_t`: a 3×3 projective matrix of 16.16 fixed-point
/// numbers, row-major (`matrix11`, `matrix12`, … `matrix33`).
///
/// Passed **by value** to `xcb_randr_set_crtc_transform`, so its layout is the
/// call's ABI, not only a reply's.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RenderTransform {
    /// The nine entries, row by row.
    pub matrix: [i32; 9],
}

/// `xcb_randr_get_crtc_transform_reply_t`. The pending filter name, its
/// parameters, the current filter name and its parameters follow it, each
/// padded to four bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct RandrGetCrtcTransformReply {
    /// `1` for a reply.
    pub response_type: u8,
    /// Padding.
    pub pad0: u8,
    /// Sequence number.
    pub sequence: u16,
    /// Extra length.
    pub length: u32,
    /// The transform the next `SetCrtcConfig` applies.
    pub pending_transform: RenderTransform,
    /// Whether the CRTC can be transformed at all.
    pub has_transforms: u8,
    /// Padding.
    pub pad1: [u8; 3],
    /// The transform in effect.
    pub current_transform: RenderTransform,
    /// Padding.
    pub pad2: [u8; 4],
    /// Bytes in the pending filter's name.
    pub pending_len: u16,
    /// Number of pending filter parameters.
    pub pending_nparams: u16,
    /// Bytes in the current filter's name.
    pub current_len: u16,
    /// Number of current filter parameters.
    pub current_nparams: u16,
}

/// `xcb_randr_set_crtc_config_reply_t`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct RandrSetCrtcConfigReply {
    /// `1` for a reply.
    pub response_type: u8,
    /// `xcb_randr_set_config_t`.
    pub status: u8,
    /// Sequence number.
    pub sequence: u16,
    /// Extra length.
    pub length: u32,
    /// Timestamp of the new configuration.
    pub timestamp: u32,
    /// Padding.
    pub pad1: [u8; 20],
}

/// `xcb_randr_create_mode_reply_t`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct RandrCreateModeReply {
    /// `1` for a reply.
    pub response_type: u8,
    /// Padding.
    pub pad0: u8,
    /// Sequence number.
    pub sequence: u16,
    /// Extra length.
    pub length: u32,
    /// The new mode's id.
    pub mode: u32,
    /// Padding.
    pub pad1: [u8; 20],
}

/// `xcb_randr_list_output_properties_reply_t`. The atoms follow it.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct RandrListOutputPropertiesReply {
    /// `1` for a reply.
    pub response_type: u8,
    /// Padding.
    pub pad0: u8,
    /// Sequence number.
    pub sequence: u16,
    /// Extra length.
    pub length: u32,
    /// How many atoms follow.
    pub num_atoms: u16,
    /// Padding.
    pub pad1: [u8; 22],
}

/// `xcb_randr_get_output_property_reply_t`. The data follows it.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct RandrGetOutputPropertyReply {
    /// `1` for a reply.
    pub response_type: u8,
    /// Bits per item: `8`, `16` or `32`; `0` when the property does not
    /// exist.
    pub format: u8,
    /// Sequence number.
    pub sequence: u16,
    /// Extra length.
    pub length: u32,
    /// The property's type atom; `0` when it does not exist.
    pub type_: u32,
    /// Bytes left after what was returned.
    pub bytes_after: u32,
    /// Items returned, each `format` bits.
    pub num_items: u32,
    /// Padding.
    pub pad0: [u8; 12],
}

/// `xcb_randr_query_output_property_reply_t`. The valid values follow it,
/// as many as `length` says.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct RandrQueryOutputPropertyReply {
    /// `1` for a reply.
    pub response_type: u8,
    /// Padding.
    pub pad0: u8,
    /// Sequence number.
    pub sequence: u16,
    /// Extra length — also the number of valid values.
    pub length: u32,
    /// Whether a change waits for the next `SetCrtcConfig`.
    pub pending: u8,
    /// Whether the valid values are a `[min, max]` pair.
    pub range: u8,
    /// Whether clients may change it.
    pub immutable: u8,
    /// Padding.
    pub pad1: [u8; 21],
}

/// `xcb_randr_screen_change_notify_event_t`: RandR's `first_event + 0`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct RandrScreenChangeNotifyEvent {
    /// Event number.
    pub response_type: u8,
    /// The screen's new rotation, as `xcb_randr_rotation_t` bits.
    pub rotation: u8,
    /// Sequence number.
    pub sequence: u16,
    /// Timestamp of the change.
    pub timestamp: u32,
    /// Timestamp of the last configuration change.
    pub config_timestamp: u32,
    /// The root window of the screen that changed.
    pub root: u32,
    /// The window the event was selected on.
    pub request_window: u32,
    /// Index into the RandR 1.0 size list.
    pub size_id: u16,
    /// Subpixel order.
    pub subpixel_order: u16,
    /// New width in pixels.
    pub width: u16,
    /// New height in pixels.
    pub height: u16,
    /// New width in millimetres.
    pub mwidth: u16,
    /// New height in millimetres.
    pub mheight: u16,
}

/// `xcb_randr_crtc_change_t`: the body of a `Notify` with sub-code
/// `CrtcChange`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct RandrCrtcChange {
    /// Timestamp of the change.
    pub timestamp: u32,
    /// The window the event was selected on.
    pub window: u32,
    /// The CRTC that changed.
    pub crtc: u32,
    /// Its mode now; `0` when it was disabled.
    pub mode: u32,
    /// Its rotation, as `xcb_randr_rotation_t` bits.
    pub rotation: u16,
    /// Padding.
    pub pad0: [u8; 2],
    /// Left edge in the screen.
    pub x: i16,
    /// Top edge.
    pub y: i16,
    /// Width in pixels.
    pub width: u16,
    /// Height in pixels.
    pub height: u16,
}

/// `xcb_randr_output_change_t`: the body of a `Notify` with sub-code
/// `OutputChange`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct RandrOutputChange {
    /// Timestamp of the change.
    pub timestamp: u32,
    /// Timestamp of the last configuration change.
    pub config_timestamp: u32,
    /// The window the event was selected on.
    pub window: u32,
    /// The output that changed.
    pub output: u32,
    /// The CRTC it is on, or `0`.
    pub crtc: u32,
    /// The CRTC's mode, or `0`.
    pub mode: u32,
    /// The CRTC's rotation.
    pub rotation: u16,
    /// `0` connected, `1` disconnected, `2` unknown.
    pub connection: u8,
    /// Subpixel order.
    pub subpixel_order: u8,
}

/// `xcb_randr_output_property_t`: the body of a `Notify` with sub-code
/// `OutputProperty`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct RandrOutputProperty {
    /// The window the event was selected on.
    pub window: u32,
    /// The output whose property changed.
    pub output: u32,
    /// Which property.
    pub atom: u32,
    /// Timestamp of the change.
    pub timestamp: u32,
    /// `0` new value, `1` deleted.
    pub status: u8,
    /// Padding.
    pub pad0: [u8; 11],
}

/// `xcb_randr_notify_event_t`, RandR's `first_event + 1`, with the union
/// arm `sub_code` selects as `B`.
///
/// One generic struct rather than the C union: each arm is a whole event of
/// its own layout, and reading one as its own type is what the union is for.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct RandrNotifyEvent<B> {
    /// Event number.
    pub response_type: u8,
    /// Which arm the body is: [`randr_notify::CRTC_CHANGE`], …
    pub sub_code: u8,
    /// Sequence number.
    pub sequence: u16,
    /// The arm.
    pub body: B,
}

/// `xcb_randr_notify_t`: the sub-codes of RandR's `Notify` event.
pub mod randr_notify {
    /// A CRTC's mode, position, rotation or outputs changed.
    pub const CRTC_CHANGE: u8 = 0;
    /// An output's CRTC, mode or connection changed.
    pub const OUTPUT_CHANGE: u8 = 1;
    /// An output property changed or was deleted.
    pub const OUTPUT_PROPERTY: u8 = 2;
}

/// The C prototypes this binding asserts about libxcb-randr.
///
/// The type is named once and used both in [`RandrLib`] and
/// in the `transmute` that fills it. Every one is copied from
/// `xcb/randr.h` and is ABI-stable across libxcb 1.x.
mod prototype {
    pub use super::super::xproto::prototype::Accessor;
    use super::super::{
        Connection,
        Cookie,
        GenericError,
    };
    use super::{
        RandrCrtcInfoReply,
        RandrGetMonitorsReply,
        RandrModeInfo,
        RandrMonitorInfoIterator,
        RandrOutputInfoReply,
        RandrOutputPrimaryReply,
        RandrQueryVersionReply,
        RandrScreenResourcesReply,
        RenderTransform,
        c_char,
        c_void,
    };

    /// `xcb_randr_query_version_cookie_t xcb_randr_query_version(
    /// xcb_connection_t *, uint32_t major, uint32_t minor)`
    pub type RandrQueryVersion = unsafe extern "C" fn(*mut Connection, u32, u32) -> Cookie;
    /// `xcb_randr_query_version_reply_t *xcb_randr_query_version_reply(…)`
    pub type RandrQueryVersionReplyFn = unsafe extern "C" fn(
        *mut Connection,
        Cookie,
        *mut *mut GenericError,
    ) -> *mut RandrQueryVersionReply;
    /// `xcb_randr_get_screen_resources_current_cookie_t
    /// xcb_randr_get_screen_resources_current(xcb_connection_t *,
    /// xcb_window_t)`, and every other RandR request whose one argument is an
    /// id: `get_output_primary`, `get_screen_size_range`,
    /// `get_crtc_gamma_size`, `get_panning`, `get_crtc_transform`,
    /// `destroy_mode_checked`, `list_output_properties`.
    pub type RandrWindowRequest = unsafe extern "C" fn(*mut Connection, u32) -> Cookie;
    /// `xcb_void_cookie_t xcb_randr_add_output_mode_checked(
    /// xcb_connection_t *, xcb_randr_output_t, xcb_randr_mode_t)`, and every
    /// other RandR request whose two arguments are ids:
    /// `delete_output_mode_checked`, `set_output_primary_checked` (window,
    /// output), `query_output_property` and `delete_output_property_checked`
    /// (output, atom).
    pub type RandrIdPairRequest = unsafe extern "C" fn(*mut Connection, u32, u32) -> Cookie;
    /// `xcb_randr_get_monitors_cookie_t xcb_randr_get_monitors(
    /// xcb_connection_t *, xcb_window_t, uint8_t get_active)`
    pub type RandrGetMonitors = unsafe extern "C" fn(*mut Connection, u32, u8) -> Cookie;
    /// `xcb_randr_monitor_info_iterator_t
    /// xcb_randr_get_monitors_monitors_iterator(
    /// const xcb_randr_get_monitors_reply_t *)`
    pub type RandrMonitorsIterator =
        unsafe extern "C" fn(*const RandrGetMonitorsReply) -> RandrMonitorInfoIterator;
    /// `void xcb_randr_monitor_info_next(xcb_randr_monitor_info_iterator_t *)`
    pub type RandrMonitorInfoNext = unsafe extern "C" fn(*mut RandrMonitorInfoIterator);
    /// `xcb_randr_set_panning_cookie_t xcb_randr_set_panning(
    /// xcb_connection_t *, xcb_randr_crtc_t, xcb_timestamp_t,
    /// uint16_t left, top, width, height, track_left, track_top, track_width,
    /// track_height, int16_t border_left, border_top, border_right,
    /// border_bottom)`
    pub type RandrSetPanning = unsafe extern "C" fn(
        *mut Connection,
        u32,
        u32,
        u16,
        u16,
        u16,
        u16,
        u16,
        u16,
        u16,
        u16,
        i16,
        i16,
        i16,
        i16,
    ) -> Cookie;
    /// `xcb_void_cookie_t xcb_randr_set_crtc_transform_checked(
    /// xcb_connection_t *, xcb_randr_crtc_t, xcb_render_transform_t transform,
    /// uint16_t filter_len, const char *filter_name,
    /// uint32_t filter_params_len, const xcb_render_fixed_t *filter_params)`
    pub type RandrSetCrtcTransform = unsafe extern "C" fn(
        *mut Connection,
        u32,
        RenderTransform,
        u16,
        *const c_char,
        u32,
        *const i32,
    ) -> Cookie;
    /// `xcb_randr_set_crtc_config_cookie_t xcb_randr_set_crtc_config(
    /// xcb_connection_t *, xcb_randr_crtc_t, xcb_timestamp_t timestamp,
    /// xcb_timestamp_t config_timestamp, int16_t x, int16_t y,
    /// xcb_randr_mode_t mode, uint16_t rotation, uint32_t outputs_len,
    /// const xcb_randr_output_t *outputs)`
    pub type RandrSetCrtcConfig = unsafe extern "C" fn(
        *mut Connection,
        u32,
        u32,
        u32,
        i16,
        i16,
        u32,
        u16,
        u32,
        *const u32,
    ) -> Cookie;
    /// `xcb_void_cookie_t xcb_randr_set_screen_size_checked(
    /// xcb_connection_t *, xcb_window_t, uint16_t width, uint16_t height,
    /// uint32_t mm_width, uint32_t mm_height)`
    pub type RandrSetScreenSize =
        unsafe extern "C" fn(*mut Connection, u32, u16, u16, u32, u32) -> Cookie;
    /// `xcb_randr_create_mode_cookie_t xcb_randr_create_mode(
    /// xcb_connection_t *, xcb_window_t, xcb_randr_mode_info_t mode_info,
    /// uint32_t name_len, const char *name)`
    pub type RandrCreateMode =
        unsafe extern "C" fn(*mut Connection, u32, RandrModeInfo, u32, *const c_char) -> Cookie;
    /// `xcb_randr_get_output_property_cookie_t xcb_randr_get_output_property(
    /// xcb_connection_t *, xcb_randr_output_t, xcb_atom_t property,
    /// xcb_atom_t type, uint32_t long_offset, uint32_t long_length,
    /// uint8_t _delete, uint8_t pending)`
    pub type RandrGetOutputProperty =
        unsafe extern "C" fn(*mut Connection, u32, u32, u32, u32, u32, u8, u8) -> Cookie;
    /// `xcb_void_cookie_t xcb_randr_change_output_property_checked(
    /// xcb_connection_t *, xcb_randr_output_t, xcb_atom_t property,
    /// xcb_atom_t type, uint8_t format, uint8_t mode, uint32_t num_units,
    /// const void *data)`
    pub type RandrChangeOutputProperty =
        unsafe extern "C" fn(*mut Connection, u32, u32, u32, u8, u8, u32, *const c_void) -> Cookie;
    /// `xcb_randr_get_screen_resources_current_reply_t
    /// *xcb_randr_get_screen_resources_current_reply(…)`
    pub type RandrScreenResourcesReplyFn = unsafe extern "C" fn(
        *mut Connection,
        Cookie,
        *mut *mut GenericError,
    )
        -> *mut RandrScreenResourcesReply;
    /// `xcb_randr_crtc_t *xcb_randr_get_screen_resources_current_crtcs(
    /// const xcb_randr_get_screen_resources_current_reply_t *)`
    pub type RandrResourcesCrtcs =
        unsafe extern "C" fn(*const RandrScreenResourcesReply) -> *mut u32;
    /// `xcb_randr_mode_info_t *xcb_randr_get_screen_resources_current_modes(
    /// const xcb_randr_get_screen_resources_current_reply_t *)`
    pub type RandrResourcesModes =
        unsafe extern "C" fn(*const RandrScreenResourcesReply) -> *mut super::RandrModeInfo;
    /// `xcb_randr_get_crtc_info_cookie_t xcb_randr_get_crtc_info(
    /// xcb_connection_t *, xcb_randr_crtc_t, xcb_timestamp_t)`, and
    /// `xcb_randr_get_output_info`, which is the same shape.
    pub type RandrInfoRequest = unsafe extern "C" fn(*mut Connection, u32, u32) -> Cookie;
    /// `xcb_randr_get_crtc_info_reply_t *xcb_randr_get_crtc_info_reply(…)`
    pub type RandrCrtcInfoReplyFn = unsafe extern "C" fn(
        *mut Connection,
        Cookie,
        *mut *mut GenericError,
    ) -> *mut RandrCrtcInfoReply;
    /// `xcb_randr_output_t *xcb_randr_get_crtc_info_outputs(
    /// const xcb_randr_get_crtc_info_reply_t *)`
    pub type RandrCrtcOutputs = unsafe extern "C" fn(*const RandrCrtcInfoReply) -> *mut u32;
    /// `xcb_randr_get_output_info_reply_t *xcb_randr_get_output_info_reply(…)`
    pub type RandrOutputInfoReplyFn = unsafe extern "C" fn(
        *mut Connection,
        Cookie,
        *mut *mut GenericError,
    ) -> *mut RandrOutputInfoReply;
    /// `uint8_t *xcb_randr_get_output_info_name(
    /// const xcb_randr_get_output_info_reply_t *)`
    pub type RandrOutputName = unsafe extern "C" fn(*const RandrOutputInfoReply) -> *mut u8;
    /// `xcb_randr_get_output_primary_reply_t
    /// *xcb_randr_get_output_primary_reply(…)`
    pub type RandrOutputPrimaryReplyFn = unsafe extern "C" fn(
        *mut Connection,
        Cookie,
        *mut *mut GenericError,
    ) -> *mut RandrOutputPrimaryReply;
    /// `xcb_void_cookie_t xcb_randr_select_input(xcb_connection_t *,
    /// xcb_window_t, uint16_t enable)`
    pub type RandrSelectInput = unsafe extern "C" fn(*mut Connection, u32, u16) -> Cookie;
}

/// libxcb-randr, when it is there.
///
/// A separate struct, loaded by [`load_randr`], rather than more fields on
/// [`Lib`](super::Lib), because "RandR is missing" has to be an ordinary runtime state —
/// see the [module docs](super).
pub struct RandrLib {
    /// `xcb_randr_id`, a data symbol libxcb fills in on first use.
    ///
    /// Held as an address rather than a pointer so the whole struct is
    /// `Send + Sync` by construction and can live in a `OnceLock` — see
    /// [`extension_ptr`](super::extension_ptr).
    pub id: usize,
    pub query_version: prototype::RandrQueryVersion,
    pub query_version_reply: prototype::RandrQueryVersionReplyFn,
    pub get_screen_resources_current: prototype::RandrWindowRequest,
    pub get_screen_resources_current_reply: prototype::RandrScreenResourcesReplyFn,
    pub resources_crtcs: prototype::RandrResourcesCrtcs,
    pub resources_modes: prototype::RandrResourcesModes,
    pub get_crtc_info: prototype::RandrInfoRequest,
    pub get_crtc_info_reply: prototype::RandrCrtcInfoReplyFn,
    pub crtc_outputs: prototype::RandrCrtcOutputs,
    pub get_output_info: prototype::RandrInfoRequest,
    pub get_output_info_reply: prototype::RandrOutputInfoReplyFn,
    pub output_name: prototype::RandrOutputName,
    pub get_output_primary: prototype::RandrWindowRequest,
    pub get_output_primary_reply: prototype::RandrOutputPrimaryReplyFn,
    pub select_input: prototype::RandrSelectInput,
    pub select_input_checked: prototype::RandrSelectInput,
    pub get_screen_resources: prototype::RandrWindowRequest,
    pub probed_resources_crtcs: prototype::Accessor<RandrScreenResourcesReply, u32>,
    pub probed_resources_outputs: prototype::Accessor<RandrScreenResourcesReply, u32>,
    pub probed_resources_modes: prototype::Accessor<RandrScreenResourcesReply, RandrModeInfo>,
    pub probed_resources_names: prototype::Accessor<RandrScreenResourcesReply, u8>,
    pub resources_outputs: prototype::Accessor<RandrScreenResourcesReply, u32>,
    pub resources_names: prototype::Accessor<RandrScreenResourcesReply, u8>,
    pub output_crtcs: prototype::Accessor<RandrOutputInfoReply, u32>,
    pub output_modes: prototype::Accessor<RandrOutputInfoReply, u32>,
    pub output_clones: prototype::Accessor<RandrOutputInfoReply, u32>,
    pub crtc_possible: prototype::Accessor<RandrCrtcInfoReply, u32>,
    pub get_screen_size_range: prototype::RandrWindowRequest,
    pub set_output_primary_checked: prototype::RandrIdPairRequest,
    pub get_monitors: prototype::RandrGetMonitors,
    pub monitors_iterator: prototype::RandrMonitorsIterator,
    pub monitor_info_next: prototype::RandrMonitorInfoNext,
    pub monitor_info_outputs: prototype::Accessor<RandrMonitorInfo, u32>,
    pub get_crtc_gamma_size: prototype::RandrWindowRequest,
    pub get_panning: prototype::RandrWindowRequest,
    pub set_panning: prototype::RandrSetPanning,
    pub get_crtc_transform: prototype::RandrWindowRequest,
    pub transform_pending_filter_name: prototype::Accessor<RandrGetCrtcTransformReply, c_char>,
    pub transform_pending_params: prototype::Accessor<RandrGetCrtcTransformReply, i32>,
    pub transform_current_filter_name: prototype::Accessor<RandrGetCrtcTransformReply, c_char>,
    pub transform_current_params: prototype::Accessor<RandrGetCrtcTransformReply, i32>,
    pub set_crtc_transform_checked: prototype::RandrSetCrtcTransform,
    pub set_crtc_config: prototype::RandrSetCrtcConfig,
    pub set_screen_size_checked: prototype::RandrSetScreenSize,
    pub create_mode: prototype::RandrCreateMode,
    pub destroy_mode_checked: prototype::RandrWindowRequest,
    pub add_output_mode_checked: prototype::RandrIdPairRequest,
    pub delete_output_mode_checked: prototype::RandrIdPairRequest,
    pub list_output_properties: prototype::RandrWindowRequest,
    pub list_output_properties_atoms: prototype::Accessor<RandrListOutputPropertiesReply, u32>,
    pub get_output_property: prototype::RandrGetOutputProperty,
    pub get_output_property_data: prototype::Accessor<RandrGetOutputPropertyReply, u8>,
    pub query_output_property: prototype::RandrIdPairRequest,
    pub query_output_property_valid_values: prototype::Accessor<RandrQueryOutputPropertyReply, i32>,
    pub change_output_property_checked: prototype::RandrChangeOutputProperty,
    pub delete_output_property_checked: prototype::RandrIdPairRequest,
}

impl core::fmt::Debug for RandrLib {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("RandrLib(libxcb-randr)")
    }
}

/// As [`SONAMES`](super::xproto::SONAMES), for libxcb-randr.
const RANDR_SONAMES: [&CStr; 2] = [c"libxcb-randr.so.0", c"libxcb-randr.so"];

static RANDR: OnceLock<Result<RandrLib, String>> = OnceLock::new();

/// Loads libxcb-randr, once per process.
///
/// A separate call from [`load`](super::load) because a missing RandR is an ordinary state
/// to degrade from rather than a reason to give up on the connection.
///
/// # Errors
///
/// As for [`load`](super::load): the `dlerror` text, or the name of the first symbol that
/// could not be resolved.
pub fn load_randr() -> Result<&'static RandrLib, &'static str> {
    match RANDR.get_or_init(load_randr_uncached) {
        Ok(lib) => Ok(lib),
        Err(message) => Err(message.as_str()),
    }
}

fn load_randr_uncached() -> Result<RandrLib, String> {
    // SAFETY: libxcb-randr, by soname.
    let handle = unsafe { open_library(&RANDR_SONAMES) };
    if handle.is_null() {
        return Err(format!(
            "cannot load libxcb-randr.so.0 or libxcb-randr.so: {}",
            last_dl_error()
        ));
    }
    /// Resolves one symbol or gives up on the whole extension.
    macro_rules! symbol {
        ($name:literal, $ty:ty) => {{
            // SAFETY: `handle` is a live `dlopen` handle and the name is a
            // NUL-terminated literal.
            let raw = unsafe { dlsym(handle, concat!($name, "\0").as_ptr().cast()) };
            if raw.is_null() {
                return Err(format!("libxcb-randr.so.0 has no symbol {}", $name));
            }
            // SAFETY: `$ty` is the prototype `xcb/randr.h` declares for this
            // symbol.
            unsafe { core::mem::transmute::<*mut c_void, $ty>(raw) }
        }};
    }
    // SAFETY: `xcb_randr_id` is a data symbol — an `xcb_extension_t` global —
    // so the `dlsym` result is its address and is not transmuted to a function.
    let id = unsafe { dlsym(handle, c"xcb_randr_id".as_ptr()) } as usize;
    if id == 0 {
        return Err("libxcb-randr.so.0 has no symbol xcb_randr_id".to_string());
    }
    Ok(RandrLib {
        id,
        query_version: symbol!("xcb_randr_query_version", prototype::RandrQueryVersion),
        query_version_reply: symbol!(
            "xcb_randr_query_version_reply",
            prototype::RandrQueryVersionReplyFn
        ),
        get_screen_resources_current: symbol!(
            "xcb_randr_get_screen_resources_current",
            prototype::RandrWindowRequest
        ),
        get_screen_resources_current_reply: symbol!(
            "xcb_randr_get_screen_resources_current_reply",
            prototype::RandrScreenResourcesReplyFn
        ),
        resources_crtcs: symbol!(
            "xcb_randr_get_screen_resources_current_crtcs",
            prototype::RandrResourcesCrtcs
        ),
        resources_modes: symbol!(
            "xcb_randr_get_screen_resources_current_modes",
            prototype::RandrResourcesModes
        ),
        get_crtc_info: symbol!("xcb_randr_get_crtc_info", prototype::RandrInfoRequest),
        get_crtc_info_reply: symbol!(
            "xcb_randr_get_crtc_info_reply",
            prototype::RandrCrtcInfoReplyFn
        ),
        crtc_outputs: symbol!(
            "xcb_randr_get_crtc_info_outputs",
            prototype::RandrCrtcOutputs
        ),
        get_output_info: symbol!("xcb_randr_get_output_info", prototype::RandrInfoRequest),
        get_output_info_reply: symbol!(
            "xcb_randr_get_output_info_reply",
            prototype::RandrOutputInfoReplyFn
        ),
        output_name: symbol!("xcb_randr_get_output_info_name", prototype::RandrOutputName),
        get_output_primary: symbol!(
            "xcb_randr_get_output_primary",
            prototype::RandrWindowRequest
        ),
        get_output_primary_reply: symbol!(
            "xcb_randr_get_output_primary_reply",
            prototype::RandrOutputPrimaryReplyFn
        ),
        select_input: symbol!("xcb_randr_select_input", prototype::RandrSelectInput),
        select_input_checked: symbol!(
            "xcb_randr_select_input_checked",
            prototype::RandrSelectInput
        ),
        get_screen_resources: symbol!(
            "xcb_randr_get_screen_resources",
            prototype::RandrWindowRequest
        ),
        probed_resources_crtcs: symbol!(
            "xcb_randr_get_screen_resources_crtcs",
            prototype::Accessor<RandrScreenResourcesReply, u32>
        ),
        probed_resources_outputs: symbol!(
            "xcb_randr_get_screen_resources_outputs",
            prototype::Accessor<RandrScreenResourcesReply, u32>
        ),
        probed_resources_modes: symbol!(
            "xcb_randr_get_screen_resources_modes",
            prototype::Accessor<RandrScreenResourcesReply, RandrModeInfo>
        ),
        probed_resources_names: symbol!(
            "xcb_randr_get_screen_resources_names",
            prototype::Accessor<RandrScreenResourcesReply, u8>
        ),
        resources_outputs: symbol!(
            "xcb_randr_get_screen_resources_current_outputs",
            prototype::Accessor<RandrScreenResourcesReply, u32>
        ),
        resources_names: symbol!(
            "xcb_randr_get_screen_resources_current_names",
            prototype::Accessor<RandrScreenResourcesReply, u8>
        ),
        output_crtcs: symbol!(
            "xcb_randr_get_output_info_crtcs",
            prototype::Accessor<RandrOutputInfoReply, u32>
        ),
        output_modes: symbol!(
            "xcb_randr_get_output_info_modes",
            prototype::Accessor<RandrOutputInfoReply, u32>
        ),
        output_clones: symbol!(
            "xcb_randr_get_output_info_clones",
            prototype::Accessor<RandrOutputInfoReply, u32>
        ),
        crtc_possible: symbol!(
            "xcb_randr_get_crtc_info_possible",
            prototype::Accessor<RandrCrtcInfoReply, u32>
        ),
        get_screen_size_range: symbol!(
            "xcb_randr_get_screen_size_range",
            prototype::RandrWindowRequest
        ),
        set_output_primary_checked: symbol!(
            "xcb_randr_set_output_primary_checked",
            prototype::RandrIdPairRequest
        ),
        get_monitors: symbol!("xcb_randr_get_monitors", prototype::RandrGetMonitors),
        monitors_iterator: symbol!(
            "xcb_randr_get_monitors_monitors_iterator",
            prototype::RandrMonitorsIterator
        ),
        monitor_info_next: symbol!(
            "xcb_randr_monitor_info_next",
            prototype::RandrMonitorInfoNext
        ),
        monitor_info_outputs: symbol!(
            "xcb_randr_monitor_info_outputs",
            prototype::Accessor<RandrMonitorInfo, u32>
        ),
        get_crtc_gamma_size: symbol!(
            "xcb_randr_get_crtc_gamma_size",
            prototype::RandrWindowRequest
        ),
        get_panning: symbol!("xcb_randr_get_panning", prototype::RandrWindowRequest),
        set_panning: symbol!("xcb_randr_set_panning", prototype::RandrSetPanning),
        get_crtc_transform: symbol!(
            "xcb_randr_get_crtc_transform",
            prototype::RandrWindowRequest
        ),
        transform_pending_filter_name: symbol!(
            "xcb_randr_get_crtc_transform_pending_filter_name",
            prototype::Accessor<RandrGetCrtcTransformReply, c_char>
        ),
        transform_pending_params: symbol!(
            "xcb_randr_get_crtc_transform_pending_params",
            prototype::Accessor<RandrGetCrtcTransformReply, i32>
        ),
        transform_current_filter_name: symbol!(
            "xcb_randr_get_crtc_transform_current_filter_name",
            prototype::Accessor<RandrGetCrtcTransformReply, c_char>
        ),
        transform_current_params: symbol!(
            "xcb_randr_get_crtc_transform_current_params",
            prototype::Accessor<RandrGetCrtcTransformReply, i32>
        ),
        set_crtc_transform_checked: symbol!(
            "xcb_randr_set_crtc_transform_checked",
            prototype::RandrSetCrtcTransform
        ),
        set_crtc_config: symbol!("xcb_randr_set_crtc_config", prototype::RandrSetCrtcConfig),
        set_screen_size_checked: symbol!(
            "xcb_randr_set_screen_size_checked",
            prototype::RandrSetScreenSize
        ),
        create_mode: symbol!("xcb_randr_create_mode", prototype::RandrCreateMode),
        destroy_mode_checked: symbol!(
            "xcb_randr_destroy_mode_checked",
            prototype::RandrWindowRequest
        ),
        add_output_mode_checked: symbol!(
            "xcb_randr_add_output_mode_checked",
            prototype::RandrIdPairRequest
        ),
        delete_output_mode_checked: symbol!(
            "xcb_randr_delete_output_mode_checked",
            prototype::RandrIdPairRequest
        ),
        list_output_properties: symbol!(
            "xcb_randr_list_output_properties",
            prototype::RandrWindowRequest
        ),
        list_output_properties_atoms: symbol!(
            "xcb_randr_list_output_properties_atoms",
            prototype::Accessor<RandrListOutputPropertiesReply, u32>
        ),
        get_output_property: symbol!(
            "xcb_randr_get_output_property",
            prototype::RandrGetOutputProperty
        ),
        get_output_property_data: symbol!(
            "xcb_randr_get_output_property_data",
            prototype::Accessor<RandrGetOutputPropertyReply, u8>
        ),
        query_output_property: symbol!(
            "xcb_randr_query_output_property",
            prototype::RandrIdPairRequest
        ),
        query_output_property_valid_values: symbol!(
            "xcb_randr_query_output_property_valid_values",
            prototype::Accessor<RandrQueryOutputPropertyReply, i32>
        ),
        change_output_property_checked: symbol!(
            "xcb_randr_change_output_property_checked",
            prototype::RandrChangeOutputProperty
        ),
        delete_output_property_checked: symbol!(
            "xcb_randr_delete_output_property_checked",
            prototype::RandrIdPairRequest
        ),
    })
}
