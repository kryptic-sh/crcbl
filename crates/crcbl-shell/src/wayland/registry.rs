//! Global binding, capability latching, singleton withdrawal, and data devices.

use core::ptr;

use crcbl_core::input::{
    DeviceId,
    Modifiers,
};

#[cfg(doc)]
use crate::Shell;
use crate::{
    MonitorId,
    PhysicalPoint,
    ShellCaps,
};

#[cfg(doc)]
use super::connection::Conn;
use super::connection::Singleton;
use super::outputs::Output;
use super::protocol::cursor_shape::wp_cursor_shape_manager_v1;
use super::protocol::fractional_scale::wp_fractional_scale_manager_v1;
use super::protocol::layer_shell::zwlr_layer_shell_v1;
use super::protocol::linux_dmabuf::zwp_linux_dmabuf_v1;
use super::protocol::pointer_constraints::zwp_pointer_constraints_v1;
use super::protocol::relative_pointer::zwp_relative_pointer_manager_v1;
use super::protocol::text_input::zwp_text_input_manager_v3;
use super::protocol::viewporter::wp_viewporter;
use super::protocol::wayland::{
    wl_compositor,
    wl_data_device_manager,
    wl_output,
    wl_registry,
    wl_seat,
};
use super::protocol::xdg_activation::xdg_activation_v1;
use super::protocol::xdg_decoration::zxdg_decoration_manager_v1;
use super::protocol::xdg_output::zxdg_output_manager_v1;
use super::protocol::xdg_shell::xdg_wm_base;
use super::{
    ObjectKind,
    PointerFrame,
    Repeat,
    Seat,
    WaylandShell,
    cursor_shape,
    data,
    dmabuf,
    ffi,
    layer,
    popup,
    text_input,
    xkb,
};

/// Versions this backend binds globals at.
///
/// Capped at what the code actually implements, never at what the compositor
/// offers: binding a higher version means promising to handle events this build
/// has never seen. `wl_output` 4 is the lowest version that reports
/// [`wl_output.name`](super::protocol::wayland::wl_output), which is the only stable
/// identifier a monitor has.
pub(super) const COMPOSITOR_VERSION: u32 = 4;

/// See [`COMPOSITOR_VERSION`]. `xdg_wm_base` 1 is all the window lifecycle
/// needs, and 3 adds `xdg_popup.reposition`, which
/// [`ShellCaps::POPUP_REPOSITION`] reports; 4 and 5 add `configure_bounds` and
/// `wm_capabilities`, which this backend does not act on. Neither 2 nor 3
/// sends an event a client did not ask for.
const WM_BASE_VERSION: u32 = 3;

/// See [`COMPOSITOR_VERSION`].
const OUTPUT_VERSION: u32 = 4;

/// `wl_seat` 8 is the lowest version whose `wl_pointer` sends
/// [`axis_value120`](super::protocol::wayland::wl_pointer) — the high-resolution wheel
/// event a smooth-scrolling UI needs, and the reason not to stop at 5.
///
/// 9 adds `axis_relative_direction` (which physical direction produced an
/// already-inverted value — informational) and 10 adds
/// `key_state.repeated`, a compositor-generated repeat. Neither is acted on
/// here, and binding 10 in particular would give this backend two repeat
/// sources with no way to reconcile them — see the [module docs](super).
const SEAT_VERSION: u32 = 8;

/// `zxdg_output_manager_v1` 2 deprecates `name`/`description` in favour of
/// `wl_output` 4's, and 3 stops sending `zxdg_output_v1.done` in favour of
/// `wl_output.done`. This backend settles outputs on `wl_output.done` either
/// way, so 3 is free.
const XDG_OUTPUT_VERSION: u32 = 3;

/// `zxdg_decoration_manager_v1` 1 is the whole protocol; 2 only adds an error
/// code for a case this backend cannot reach (it never orphans a decoration).
const DECORATION_VERSION: u32 = 1;

/// `wl_data_device_manager` 3 is the version that has drag-and-drop actions:
/// `wl_data_offer.set_actions`/`finish` and `wl_data_source.set_actions`. A
/// version-1 or -2 device works for the clipboard and negotiates no action at
/// all, which is why every `set_actions` in [`data_device`](super::data_device) is version-guarded.
///
/// 4 adds only `wl_data_device_manager.release`, a destructor for the manager
/// itself. This backend destroys the manager proxy client-side at shutdown, on
/// a connection that is being closed in the same breath, so there is nothing to
/// tell the compositor and nothing to gain — see [`COMPOSITOR_VERSION`] for the
/// rule about binding versions the code does not implement.
const DATA_DEVICE_VERSION: u32 = 3;

impl WaylandShell {
    /// The capability set, computed once from the globals that actually bound.
    ///
    /// [`caps`](crate::caps) requires this to be latched: a Wayland compositor
    /// may advertise a global after startup, and a renderer that chose the blit
    /// path at init cannot be told mid-frame that it should have chosen the
    /// viewport path. So this runs at the end of [`open`](Self::open) and never
    /// again — a protocol that appears later stays unavailable until the next
    /// run.
    pub(super) fn latch_caps(&self) -> ShellCaps {
        let mut caps = ShellCaps::MULTI_WINDOW | ShellCaps::EVENT_WAIT;
        caps.set(ShellCaps::HW_UPSCALE, !self.conn.viewporter.is_null());
        caps.set(
            ShellCaps::FRACTIONAL_SCALE,
            !self.conn.fractional_scale_manager.is_null() && !self.conn.viewporter.is_null(),
        );
        caps.set(
            ShellCaps::SERVER_DECORATIONS,
            !self.conn.decoration_manager.is_null(),
        );
        caps.set(
            ShellCaps::RAW_POINTER_MOTION,
            !self.conn.relative_pointer_manager.is_null(),
        );
        // `pointer-constraints` advertises both forms in one global; the seam
        // keeps them as separate bits because other platforms do not.
        let constraints = !self.conn.pointer_constraints.is_null();
        caps.set(ShellCaps::POINTER_LOCK, constraints);
        caps.set(ShellCaps::POINTER_CONFINE, constraints);
        // Both bits come from one global, because on Wayland they are one
        // protocol: a `wl_data_device` is the clipboard *and* the drop target,
        // and a compositor cannot offer one without the other. The seam keeps
        // them separate because other platforms can — a browser has a clipboard
        // behind a permission prompt and file drops without one.
        let data_device = !self.conn.data_device_manager.is_null();
        caps.set(ShellCaps::CLIPBOARD, data_device);
        caps.set(ShellCaps::DRAG_DROP, data_device);
        // Dead keys and Compose sequences are libxkbcommon's compose module,
        // so they need the library and nothing from the compositor. An input
        // method's pre-edit and commits come only through `text-input-v3`
        // (see `text_input`), which the registry listing has bound by now or
        // will not bind this run.
        caps.set(ShellCaps::TEXT_COMPOSE, xkb::available());
        caps.set(ShellCaps::TEXT_IME, !self.conn.text_input_manager.is_null());
        // A layer surface's exclusive zone is how it reserves an edge, so the
        // one global gives both.
        let layer_shell = !self.conn.layer_shell.is_null();
        caps.set(ShellCaps::PANEL, layer_shell);
        caps.set(ShellCaps::PANEL_RESERVE, layer_shell);
        // `keyboard_interactivity = exclusive`, which the compositor holds.
        caps.set(ShellCaps::PANEL_EXCLUSIVE_KEYBOARD, layer_shell);
        // Each pointer's shape device hangs off the manager, which the registry
        // listing has bound by now or will not bind this run.
        caps.set(
            ShellCaps::CURSOR_SHAPE,
            !self.conn.cursor_shape_manager.is_null(),
        );
        // A compositor blends every surface by its buffer's alpha unless the
        // client declares a region opaque, which this backend never does, so a
        // swapchain with premultiplied alpha is all a transparent window needs.
        caps.insert(ShellCaps::TRANSPARENT);
        // `wl_surface.set_input_region` is core protocol on every surface.
        caps.insert(ShellCaps::INPUT_REGION);
        // So is `wl_surface.frame`, which the compositor answers when it wants
        // the surface's next frame.
        caps.insert(ShellCaps::FRAME_CALLBACK);
        // `xdg_wm_base`, which `open` requires, has had popups from version 1,
        // and moves them from version 3.
        caps.insert(ShellCaps::POPUP);
        // AT-SPI is D-Bus, not Wayland: every window gets an adapter, which
        // reaches a reader whenever the session has an accessibility bus.
        #[cfg(feature = "accesskit")]
        caps.insert(ShellCaps::ACCESSIBILITY);
        caps.set(
            ShellCaps::POPUP_REPOSITION,
            !self.conn.wm_base.is_null()
                // SAFETY: a live proxy, checked non-null just above.
                && unsafe { ffi::proxy_version(self.conn.wm_base) } >= popup::REPOSITION_SINCE,
        );
        caps
    }

    /// Binds one global, if it is one we want.
    #[expect(
        clippy::too_many_lines,
        reason = "one arm per protocol; splitting it would only move the same \
                  list somewhere a reader has to follow to"
    )]
    pub(super) fn bind_global(&mut self, name: u32, interface: &str, version: u32) {
        let registry = self.conn.registry;
        /// Binds a global into a field of [`Conn`], at the version we cap it to.
        macro_rules! bind {
            ($field:ident, $module:path, $version:expr, $slot:expr) => {{
                use $module as target;
                if self.conn.$field.is_null() {
                    // SAFETY: `registry` is live, and `bind` marshals the
                    // interface descriptor's own name and the version asked for.
                    self.conn.$field = unsafe {
                        wl_registry::bind(registry, name, &target::INTERFACE, version.min($version))
                    };
                    if !self.conn.$field.is_null() {
                        // Which registry name this slot was filled from, so a
                        // later `global_remove` can be matched to it — see
                        // [`withdraw_singleton`](Self::withdraw_singleton).
                        self.singletons.push((name, $slot));
                    }
                }
            }};
        }
        match interface {
            "wl_compositor" => bind!(
                compositor,
                wl_compositor,
                COMPOSITOR_VERSION,
                Singleton::Compositor
            ),
            "xdg_wm_base" => {
                // Only watch the proxy the *first* time. A compositor may
                // advertise two globals of the same interface, and re-watching
                // an already-bound one pushed a duplicate into `Sink::objects`
                // and made libwayland log "proxy already has a dispatcher".
                let fresh = self.conn.wm_base.is_null();
                bind!(wm_base, xdg_wm_base, WM_BASE_VERSION, Singleton::WmBase);
                if fresh {
                    let proxy = self.conn.wm_base;
                    self.conn.watch(proxy, ObjectKind::WmBase);
                }
            }
            "wp_viewporter" => bind!(viewporter, wp_viewporter, 1, Singleton::Viewporter),
            "wp_fractional_scale_manager_v1" => {
                bind!(
                    fractional_scale_manager,
                    wp_fractional_scale_manager_v1,
                    1,
                    Singleton::FractionalScaleManager
                );
            }
            "zxdg_output_manager_v1" => {
                bind!(
                    xdg_output_manager,
                    zxdg_output_manager_v1,
                    XDG_OUTPUT_VERSION,
                    Singleton::XdgOutputManager
                );
            }
            "zxdg_decoration_manager_v1" => {
                bind!(
                    decoration_manager,
                    zxdg_decoration_manager_v1,
                    DECORATION_VERSION,
                    Singleton::DecorationManager
                );
            }
            "zwp_relative_pointer_manager_v1" => {
                bind!(
                    relative_pointer_manager,
                    zwp_relative_pointer_manager_v1,
                    1,
                    Singleton::RelativePointerManager
                );
            }
            "zwp_pointer_constraints_v1" => {
                bind!(
                    pointer_constraints,
                    zwp_pointer_constraints_v1,
                    1,
                    Singleton::PointerConstraints
                );
            }
            "wl_data_device_manager" => {
                bind!(
                    data_device_manager,
                    wl_data_device_manager,
                    DATA_DEVICE_VERSION,
                    Singleton::DataDeviceManager
                );
            }
            "zwlr_layer_shell_v1" => {
                bind!(
                    layer_shell,
                    zwlr_layer_shell_v1,
                    layer::LAYER_SHELL_VERSION,
                    Singleton::LayerShell
                );
            }
            "zwp_text_input_manager_v3" => {
                bind!(
                    text_input_manager,
                    zwp_text_input_manager_v3,
                    text_input::TEXT_INPUT_VERSION,
                    Singleton::TextInputManager
                );
            }
            // Below version 4 there is no feedback to read, and binding the
            // manager would buy nothing.
            "zwp_linux_dmabuf_v1" if version >= dmabuf::DMABUF_VERSION => {
                bind!(
                    dmabuf,
                    zwp_linux_dmabuf_v1,
                    dmabuf::DMABUF_VERSION,
                    Singleton::Dmabuf
                );
                self.add_dmabuf_feedback();
            }
            "wp_cursor_shape_manager_v1" => {
                bind!(
                    cursor_shape_manager,
                    wp_cursor_shape_manager_v1,
                    cursor_shape::CURSOR_SHAPE_VERSION,
                    Singleton::CursorShapeManager
                );
            }
            // Version 1 is the only one there is.
            "xdg_activation_v1" => {
                bind!(activation, xdg_activation_v1, 1, Singleton::Activation);
            }
            "wl_output" => {
                // SAFETY: `registry` is live; see the macro above.
                let proxy = unsafe {
                    wl_registry::bind(
                        registry,
                        name,
                        &wl_output::INTERFACE,
                        version.min(OUTPUT_VERSION),
                    )
                };
                if proxy.is_null() {
                    return;
                }
                self.conn.watch(proxy, ObjectKind::Output);
                let id = MonitorId(self.next_monitor_id);
                // Never reused within a session, which is the obligation
                // `monitor`'s docs put on a backend in place of a generation.
                self.next_monitor_id += 1;
                self.outputs.push(Output {
                    proxy: proxy as usize,
                    xdg: ptr::null_mut(),
                    global: name,
                    id,
                    x: 0,
                    y: 0,
                    width: 0,
                    height: 0,
                    refresh_millihertz: 0,
                    scale: 1,
                    logical_x: 0,
                    logical_y: 0,
                    logical_width: 0,
                    logical_height: 0,
                    name: format!("wl-output-{}", id.0),
                    connector: None,
                    settled: false,
                });
            }
            "wl_seat" => {
                // SAFETY: `registry` is live; see the macro above.
                let proxy = unsafe {
                    wl_registry::bind(
                        registry,
                        name,
                        &wl_seat::INTERFACE,
                        version.min(SEAT_VERSION),
                    )
                };
                if proxy.is_null() {
                    return;
                }
                self.conn.watch(proxy, ObjectKind::Seat);
                let device = DeviceId(self.next_device_id);
                self.next_device_id += 1;
                self.seats.push(Seat {
                    proxy,
                    global: name,
                    device,
                    capabilities: 0,
                    pointer: ptr::null_mut(),
                    keyboard: ptr::null_mut(),
                    relative_pointer: ptr::null_mut(),
                    cursor_shape: ptr::null_mut(),
                    data: None,
                    enter_serial: 0,
                    last_serial: 0,
                    press_serial: 0,
                    pointer_focus: None,
                    pointer_position: PhysicalPoint::ORIGIN,
                    frame: PointerFrame::default(),
                    keyboard_focus: None,
                    keymap: None,
                    modifiers: Modifiers::empty(),
                    held: Vec::new(),
                    repeat: Repeat::default(),
                    text_input: None,
                });
            }
            _ => {}
        }
    }

    /// Lets go of a singleton global the compositor has withdrawn.
    ///
    /// **A withdrawn global is not a dead session, and the proxy must not stay
    /// in its slot.** `wl_registry.global_remove` says the bound object is
    /// inert from that point: requests to it are ignored. It is not null,
    /// though, so [`bind_global`](Self::bind_global)'s `is_null` guard would
    /// refuse to bind the *replacement* a compositor advertises when the same
    /// interface comes back — and every later request would go to the inert
    /// object. Clearing the slot is the whole of what makes a re-advertisement
    /// bind, and it is why the call sites that marshal on these read them for
    /// null: after this, "the compositor has one" is a question with two
    /// answers again.
    ///
    /// **Objects already created from the global are not affected**, which is
    /// each protocol's own wording for its destructor and the reason a window
    /// survives its factory going away. What a withdrawal costs is the ability
    /// to make *new* ones until it returns.
    ///
    /// [`caps`](Shell::caps) is latched at [`open`](Self::open) and is
    /// deliberately not recomputed here: the seam requires a capability set
    /// that does not move under a caller. So a withdrawal is never a bit going
    /// out. The two requests that cannot be served without their global —
    /// [`create_window`](Shell::create_window) and
    /// [`clipboard_offer`](Shell::clipboard_offer) — fail by name instead;
    /// the optional ones (a decoration, a viewport, a pointer constraint) go
    /// on reporting the capability and quietly doing nothing, which is what
    /// the inert proxy did before this and is a gap this does not close.
    pub(super) fn withdraw_singleton(&mut self, name: u32) {
        let Some(index) = self.singletons.iter().position(|(bound, _)| *bound == name) else {
            return;
        };
        let (_, slot) = self.singletons.remove(index);
        // Taken out of the slot first: both destructors below free the proxy,
        // and a copy left in `Conn` would be a dangling pointer for whatever
        // reads the field next.
        let proxy = core::mem::replace(slot.slot(&mut self.conn), ptr::null_mut());
        match slot {
            // Neither has a destructor at the version this backend binds —
            // `wl_compositor.release` arrived in 7 and
            // `wl_data_device_manager.release` in 4, and see
            // [`COMPOSITOR_VERSION`] for why the cap is what the code
            // implements. The compositor keeps the object until the connection
            // closes, which is the same bargain `Drop` already makes for them.
            Singleton::Compositor | Singleton::DataDeviceManager => self.conn.destroy(proxy),
            // `xdg_wm_base.destroy` is a **protocol error** — `defunct_surfaces`,
            // which disconnects the client — while any `xdg_surface` made from
            // it is still alive, and every open window holds one. So the
            // destructor is sent only when there are none, and the proxy is
            // dropped client-side otherwise.
            Singleton::WmBase => {
                if self.windows.is_empty() {
                    // SAFETY: `proxy` is live on this connection and
                    // `destroy` is `xdg_wm_base`'s own destructor.
                    unsafe { self.conn.release(proxy, xdg_wm_base::destroy) };
                } else {
                    self.conn.destroy(proxy);
                }
            }
            // The rest each say, in their own protocol, that destroying the
            // manager leaves the objects it created alone.
            // SAFETY: `proxy` is live on this connection and each destructor is
            // its own interface's.
            Singleton::Viewporter => unsafe { self.conn.release(proxy, wp_viewporter::destroy) },
            Singleton::FractionalScaleManager => unsafe {
                self.conn
                    .release(proxy, wp_fractional_scale_manager_v1::destroy);
            },
            Singleton::XdgOutputManager => unsafe {
                self.conn.release(proxy, zxdg_output_manager_v1::destroy);
            },
            Singleton::DecorationManager => unsafe {
                self.conn
                    .release(proxy, zxdg_decoration_manager_v1::destroy);
            },
            Singleton::RelativePointerManager => unsafe {
                self.conn
                    .release(proxy, zwp_relative_pointer_manager_v1::destroy);
            },
            Singleton::PointerConstraints => unsafe {
                self.conn
                    .release(proxy, zwp_pointer_constraints_v1::destroy);
            },
            // `zwlr_layer_shell_v1.destroy` arrived in version 3.
            Singleton::LayerShell => unsafe {
                self.conn
                    .release_since(proxy, 3, zwlr_layer_shell_v1::destroy);
            },
            Singleton::TextInputManager => unsafe {
                self.conn.release(proxy, zwp_text_input_manager_v3::destroy);
            },
            Singleton::CursorShapeManager => unsafe {
                self.conn
                    .release(proxy, wp_cursor_shape_manager_v1::destroy);
            },
            Singleton::Activation => unsafe {
                self.conn.release(proxy, xdg_activation_v1::destroy);
            },
            // The feedback first: it was made from the manager, and the
            // device it named goes with it.
            Singleton::Dmabuf => {
                self.remove_dmabuf_feedback();
                // SAFETY: as above.
                unsafe { self.conn.release(proxy, zwp_linux_dmabuf_v1::destroy) };
            }
        }
        self.conn.flush();
        crcbl_core::log::warn!(
            "the compositor withdrew {}; it will be bound again if it is re-advertised",
            slot.interface().to_string_lossy()
        );
    }

    /// Gives every seat a `wl_data_device`, once there is a manager to make one
    /// with.
    ///
    /// Called after each registry batch for the same reason
    /// [`ensure_xdg_outputs`](Self::ensure_xdg_outputs) is: the order globals
    /// arrive in is the compositor's choice, and a `wl_seat` announced before
    /// `wl_data_device_manager` would otherwise never get a clipboard. A seat
    /// that appears *later* is covered too, because it goes through the same
    /// registry batch.
    pub(super) fn ensure_data_devices(&mut self) {
        if self.conn.data_device_manager.is_null() {
            return;
        }
        let manager = self.conn.data_device_manager;
        for index in 0..self.seats.len() {
            if self.seats[index].data.is_some() {
                continue;
            }
            let seat = self.seats[index].proxy;
            // SAFETY: the manager and the seat are both live on this
            // connection; `get_data_device` creates the per-seat endpoint.
            let device = unsafe { wl_data_device_manager::get_data_device(manager, seat) };
            if device.is_null() {
                continue;
            }
            self.conn.watch(device, ObjectKind::DataDevice);
            self.seats[index].data = Some(data::Device::new(device));
        }
        self.conn.flush();
    }
}
