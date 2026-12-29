//! Wayland display connection, bound globals, and non-blocking event draining.

use core::ffi::{
    CStr,
    c_int,
};
use std::os::fd::AsRawFd as _;

use crcbl_wayland::{
    Disconnected,
    Display,
};

#[cfg(doc)]
use crate::Shell;
use crate::{
    ShellBackend,
    ShellError,
};

use super::ffi::{
    self,
    Lib,
    WlProxy,
};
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
};
use super::protocol::xdg_activation::xdg_activation_v1;
use super::protocol::xdg_decoration::zxdg_decoration_manager_v1;
use super::protocol::xdg_output::zxdg_output_manager_v1;
use super::protocol::xdg_shell::xdg_wm_base;
use super::{
    ObjectKind,
    Sink,
};
#[cfg(doc)]
use super::{
    Output,
    Seat,
    WaylandShell,
};

/// The connection and the globals bound on it.
pub(super) struct Conn {
    pub(super) lib: &'static Lib,
    /// The connection. Declared before nothing it outlives: `Drop` destroys
    /// every proxy and frees [`sink`](Self::sink) before the fields drop, and
    /// dropping this closes the display.
    pub(super) display: Display,
    pub(super) registry: *mut WlProxy,
    pub(super) compositor: *mut WlProxy,
    pub(super) wm_base: *mut WlProxy,
    pub(super) xdg_output_manager: *mut WlProxy,
    pub(super) decoration_manager: *mut WlProxy,
    pub(super) fractional_scale_manager: *mut WlProxy,
    pub(super) viewporter: *mut WlProxy,
    pub(super) relative_pointer_manager: *mut WlProxy,
    pub(super) pointer_constraints: *mut WlProxy,
    pub(super) data_device_manager: *mut WlProxy,
    pub(super) layer_shell: *mut WlProxy,
    pub(super) text_input_manager: *mut WlProxy,
    pub(super) cursor_shape_manager: *mut WlProxy,
    pub(super) activation: *mut WlProxy,
    pub(super) dmabuf: *mut WlProxy,
    /// Owned by the connection, reached only as a raw pointer; see [`Sink`].
    pub(super) sink: *mut Sink,
}

/// A global this backend binds exactly **one** of.
///
/// [`Conn`]'s fields are bare pointers with no memory of where they came from,
/// and `wl_registry.global_remove` names only a registry id — so a shell that
/// wants to let go of a withdrawn global has to have written the two down
/// together. That is what [`WaylandShell::singletons`] holds and this names.
///
/// `wl_output` and `wl_seat` are not here: a compositor advertises many of
/// each, so they are kept in [`Output`] and [`Seat`] with their own `global`
/// fields, and removed one instance at a time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Singleton {
    Compositor,
    WmBase,
    Viewporter,
    FractionalScaleManager,
    XdgOutputManager,
    DecorationManager,
    RelativePointerManager,
    PointerConstraints,
    DataDeviceManager,
    LayerShell,
    TextInputManager,
    CursorShapeManager,
    Activation,
    Dmabuf,
}

impl Singleton {
    /// The [`Conn`] field this global is kept in.
    pub(super) fn slot(self, conn: &mut Conn) -> &mut *mut WlProxy {
        match self {
            Self::Compositor => &mut conn.compositor,
            Self::WmBase => &mut conn.wm_base,
            Self::Viewporter => &mut conn.viewporter,
            Self::FractionalScaleManager => &mut conn.fractional_scale_manager,
            Self::XdgOutputManager => &mut conn.xdg_output_manager,
            Self::DecorationManager => &mut conn.decoration_manager,
            Self::RelativePointerManager => &mut conn.relative_pointer_manager,
            Self::PointerConstraints => &mut conn.pointer_constraints,
            Self::DataDeviceManager => &mut conn.data_device_manager,
            Self::LayerShell => &mut conn.layer_shell,
            Self::TextInputManager => &mut conn.text_input_manager,
            Self::CursorShapeManager => &mut conn.cursor_shape_manager,
            Self::Activation => &mut conn.activation,
            Self::Dmabuf => &mut conn.dmabuf,
        }
    }

    /// The interface's own name, taken from the generated descriptor rather
    /// than spelled again here.
    pub(super) fn interface(self) -> &'static CStr {
        match self {
            Self::Compositor => wl_compositor::NAME,
            Self::WmBase => xdg_wm_base::NAME,
            Self::Viewporter => wp_viewporter::NAME,
            Self::FractionalScaleManager => wp_fractional_scale_manager_v1::NAME,
            Self::XdgOutputManager => zxdg_output_manager_v1::NAME,
            Self::DecorationManager => zxdg_decoration_manager_v1::NAME,
            Self::RelativePointerManager => zwp_relative_pointer_manager_v1::NAME,
            Self::PointerConstraints => zwp_pointer_constraints_v1::NAME,
            Self::DataDeviceManager => wl_data_device_manager::NAME,
            Self::LayerShell => zwlr_layer_shell_v1::NAME,
            Self::TextInputManager => zwp_text_input_manager_v3::NAME,
            Self::CursorShapeManager => wp_cursor_shape_manager_v1::NAME,
            Self::Activation => xdg_activation_v1::NAME,
            Self::Dmabuf => zwp_linux_dmabuf_v1::NAME,
        }
    }
}

impl Conn {
    /// The event queue, as a mutable reference.
    ///
    /// Takes `&mut self` even though the pointer would allow `&self`: the
    /// dispatcher's `&mut Sink` and this one must never overlap, and requiring
    /// a unique borrow of the connection to get one is the cheapest way to make
    /// that visible at every call site.
    pub(super) fn sink(&mut self) -> &mut Sink {
        // SAFETY: `self.sink` came from `Box::into_raw` and is live for the
        // connection's lifetime. The dispatcher is the only other holder of a
        // reference to it, and it runs only inside a libwayland call that
        // dispatches the default queue: `Conn::drain`'s, or a round trip by
        // the `wayland-e2e` scaffolding. No such call is made while the
        // reference returned here is alive, since each use of it ends with the
        // statement that takes it.
        unsafe { &mut *self.sink }
    }

    /// Attaches the dispatcher to `proxy` and records what it is.
    pub(super) fn watch(&mut self, proxy: *mut WlProxy, kind: ObjectKind) {
        self.sink().watch(proxy, kind);
    }

    /// Destroys a proxy client-side and stops routing its events.
    ///
    /// For an object whose interface has **no** destructor request. Anything
    /// with one must go through [`release`](Self::release) instead, or the
    /// compositor never learns the object is gone — which for a
    /// `zwp_locked_pointer_v1` means the pointer stays locked forever.
    pub(super) fn destroy(&mut self, proxy: *mut WlProxy) {
        if proxy.is_null() {
            return;
        }
        self.sink().forget(proxy as usize);
        // SAFETY: `proxy` is live on this connection and is not used again —
        // every caller clears its own copy of the pointer.
        unsafe { (self.lib.proxy_destroy)(proxy) };
    }

    /// Sends a protocol destructor and stops routing the proxy's events.
    ///
    /// The generated destructor wrappers marshal with `WL_MARSHAL_FLAG_DESTROY`,
    /// which both tells the compositor and frees the proxy, so this must not be
    /// followed by a [`destroy`](Self::destroy).
    ///
    /// # Safety
    ///
    /// `destructor` must be the generated destructor request of `proxy`'s own
    /// interface, and `proxy` must be live on this connection.
    pub(super) unsafe fn release(
        &mut self,
        proxy: *mut WlProxy,
        destructor: unsafe fn(*mut WlProxy),
    ) {
        if proxy.is_null() {
            return;
        }
        self.sink().forget(proxy as usize);
        // SAFETY: the caller guarantees `destructor` belongs to this proxy's
        // interface and that the proxy is live.
        unsafe { destructor(proxy) };
    }

    /// [`release`](Self::release), but only if the proxy was bound at a
    /// version that has the destructor.
    ///
    /// `wl_pointer.release` and `wl_keyboard.release` arrived in `wl_seat`
    /// version 3. Sending a request a proxy's bound version does not have is a
    /// protocol error that disconnects the client — so on a hypothetical
    /// version-1 or -2 seat the proxy is dropped client-side instead. The
    /// server keeps its object until the seat goes, which is the same outcome
    /// those versions offered in the first place.
    ///
    /// # Safety
    ///
    /// As [`release`](Self::release).
    pub(super) unsafe fn release_since(
        &mut self,
        proxy: *mut WlProxy,
        since: u32,
        destructor: unsafe fn(*mut WlProxy),
    ) {
        if proxy.is_null() {
            return;
        }
        // SAFETY: the caller guarantees the proxy is live.
        if unsafe { ffi::proxy_version(proxy) } >= since {
            // SAFETY: the caller guarantees `destructor` is this interface's.
            unsafe { self.release(proxy, destructor) };
        } else {
            self.destroy(proxy);
        }
    }

    pub(super) fn display_proxy(&self) -> *mut WlProxy {
        self.display.as_proxy()
    }

    /// Sends everything queued.
    ///
    /// Best effort: a socket too full to take it all keeps the rest for the
    /// next flush, and a connection that has failed says so on the next
    /// [`drain`](Self::drain), which is where the shell can report it.
    pub(super) fn flush(&self) {
        if let Err(error) = self.display.flush() {
            crcbl_core::log::trace!("wayland: flush left requests queued: {error}");
        }
    }

    /// A blocking round trip: send everything, then wait for the server to
    /// answer a `wl_display.sync`.
    ///
    /// Used during [`WaylandShell::open`], where blocking is correct — there
    /// is no frame loop yet, and the alternative is a shell that reports no
    /// monitors for the first few frames — and by
    /// [`activation_token`](WaylandShell::activation_token), whose answer
    /// comes only as an event.
    pub(super) fn roundtrip(&self) -> Result<(), ShellError> {
        self.display.roundtrip().map(drop).map_err(disconnected)
    }

    /// Non-blocking read + dispatch. See [`WaylandShell::pump`].
    ///
    /// `aux` are clipboard-transfer pipes: they never drive the protocol, and
    /// they are in the wait so that a blocked editor wakes when a paste's bytes
    /// arrive rather than sleeping on them.
    ///
    /// libwayland's documented non-blocking read sequence, written out rather
    /// than replaced by `wl_display_dispatch`, which blocks.
    pub(super) fn drain(&self, timeout_ms: c_int, aux: &[c_int]) -> Result<(), ShellError> {
        let display = &self.display;
        let mut dispatched = display.dispatch_pending().map_err(disconnected)?;
        // `prepare_read` fails while this thread still has queued events;
        // dispatch them and try again. Bounded by the queue, not by time.
        let read = loop {
            if let Some(read) = display.prepare_read() {
                break read;
            }
            dispatched += display.dispatch_pending().map_err(disconnected)?;
        };
        // **Events already in hand end the wait.** Another reader of this
        // display — Mesa's Vulkan WSI, during a present — moves our events off
        // the socket into the queue without dispatching them, so they are only
        // dispatched here, and the socket they came from is quiet. Sleeping on
        // it held a pointer press until the next unrelated event, up to a whole
        // timeout late.
        let timeout_ms = if dispatched > 0 { 0 } else { timeout_ms };
        if display.flush().is_err() && timeout_ms != 0 {
            // A full socket with nothing to read would otherwise block for the
            // whole timeout waiting for a peer that is waiting for us. Dropping
            // the guard cancels the read.
            return Ok(());
        }
        if ffi::poll_readable_with(display.as_raw_fd(), aux, timeout_ms) {
            read.read().map_err(disconnected)?;
        } else {
            drop(read);
        }
        display.dispatch_pending().map_err(disconnected)?;
        Ok(())
    }
}

/// The shell's error for a connection libwayland has marked dead.
fn disconnected(error: Disconnected) -> ShellError {
    ShellError::Disconnected {
        backend: ShellBackend::Wayland,
        detail: error.to_string(),
    }
}
