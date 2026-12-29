//! libwayland event dispatcher and raw event decoding.

use core::ffi::{
    c_int,
    c_void,
};
use core::ptr;

#[cfg(doc)]
use super::WaylandShell;
#[cfg(doc)]
use super::connection::Conn;
#[cfg(feature = "wayland-e2e")]
use super::e2e;
use super::ffi::{
    self,
    Lib,
    WlArgument,
    WlMessage,
    WlProxy,
};
use super::protocol::fractional_scale::wp_fractional_scale_v1;
use super::protocol::layer_shell::zwlr_layer_surface_v1;
use super::protocol::linux_dmabuf::zwp_linux_dmabuf_feedback_v1;
use super::protocol::relative_pointer::zwp_relative_pointer_v1;
use super::protocol::wayland::{
    wl_callback,
    wl_data_device,
    wl_data_offer,
    wl_data_source,
    wl_keyboard,
    wl_output,
    wl_pointer,
    wl_registry,
    wl_seat,
    wl_surface,
};
use super::protocol::xdg_activation::xdg_activation_token_v1;
use super::protocol::xdg_decoration::zxdg_toplevel_decoration_v1;
use super::protocol::xdg_output::zxdg_output_v1;
use super::protocol::xdg_shell::{
    xdg_popup,
    xdg_surface,
    xdg_toplevel,
    xdg_wm_base,
};
use super::{
    dmabuf,
    text_input,
};

/// Which interface a proxy we attached a dispatcher to belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ObjectKind {
    Registry,
    WmBase,
    Output,
    XdgOutput,
    Surface,
    XdgSurface,
    XdgToplevel,
    XdgPopup,
    LayerSurface,
    Decoration,
    FractionalScale,
    /// A `wl_callback` from `wl_surface.frame`; see [`frame`](super::frame).
    FrameCallback,
    /// The default `zwp_linux_dmabuf_feedback_v1`; see [`dmabuf`].
    DmabufFeedback,
    Seat,
    Pointer,
    Keyboard,
    RelativePointer,
    TextInput,
    DataDevice,
    DataOffer,
    DataSource,
    /// An `xdg_activation_token_v1`; see [`activation`](super::activation).
    ActivationToken,
    /// A proxy whose events we deliberately do not read.
    ///
    /// Attaching a do-nothing dispatcher rather than leaving the proxy bare:
    /// libwayland logs a warning for every event delivered to a listener-less
    /// proxy, which buries the compositor log the e2e harness prints on failure.
    Ignored,
}

/// One decoded event, with every borrow already copied out.
///
/// The dispatcher runs *inside* libwayland, where strings and arrays point into
/// closure storage that dies when it returns. Copying here rather than
/// borrowing is what lets [`Sink`] be a plain queue that the pump drains
/// afterwards, with no reentrancy and no lifetimes crossing the FFI boundary.
#[derive(Clone, Debug)]
pub(super) enum RawEvent {
    Global {
        name: u32,
        interface: String,
        version: u32,
    },
    GlobalRemove {
        name: u32,
    },
    Ping {
        serial: u32,
    },
    OutputGeometry {
        output: usize,
        x: i32,
        y: i32,
    },
    OutputMode {
        output: usize,
        flags: u32,
        width: i32,
        height: i32,
        refresh: i32,
    },
    OutputScale {
        output: usize,
        factor: i32,
    },
    OutputName {
        output: usize,
        name: String,
    },
    OutputDone {
        output: usize,
    },
    XdgOutputPosition {
        xdg_output: usize,
        x: i32,
        y: i32,
    },
    XdgOutputSize {
        xdg_output: usize,
        width: i32,
        height: i32,
    },
    XdgOutputName {
        xdg_output: usize,
        name: String,
    },
    SurfaceEnter {
        surface: usize,
        output: usize,
    },
    SurfaceLeave {
        surface: usize,
        output: usize,
    },
    FrameDone {
        callback: usize,
    },
    XdgSurfaceConfigure {
        xdg_surface: usize,
        serial: u32,
    },
    ToplevelConfigure {
        toplevel: usize,
        width: i32,
        height: i32,
        states: Vec<u32>,
    },
    ToplevelClose {
        toplevel: usize,
    },
    /// The size and place the compositor gave a popup; completed by the
    /// `xdg_surface.configure` that follows, as a toplevel's is.
    PopupConfigure {
        popup: usize,
        width: i32,
        height: i32,
    },
    /// The compositor dismissed a popup: a click outside a grabbing one, or its
    /// parent going.
    PopupDone {
        popup: usize,
    },
    LayerConfigure {
        layer_surface: usize,
        serial: u32,
        width: u32,
        height: u32,
    },
    /// The compositor will not show the panel again: its output went, or the
    /// user removed it.
    LayerClosed {
        layer_surface: usize,
    },
    DecorationConfigure {
        decoration: usize,
        mode: u32,
    },
    PreferredScale {
        object: usize,
        scale: u32,
    },
    SeatCapabilities {
        seat: usize,
        capabilities: u32,
    },
    PointerEnter {
        pointer: usize,
        serial: u32,
        surface: usize,
        x: i32,
        y: i32,
    },
    PointerLeave {
        pointer: usize,
        serial: u32,
        surface: usize,
    },
    PointerMotion {
        pointer: usize,
        time: u32,
        x: i32,
        y: i32,
    },
    PointerButton {
        pointer: usize,
        serial: u32,
        time: u32,
        button: u32,
        state: u32,
    },
    PointerAxis {
        pointer: usize,
        time: u32,
        axis: u32,
        value: i32,
    },
    PointerAxisSource {
        pointer: usize,
        source: u32,
    },
    PointerAxisDiscrete {
        pointer: usize,
        axis: u32,
        discrete: i32,
    },
    PointerAxisValue120 {
        pointer: usize,
        axis: u32,
        value120: i32,
    },
    PointerFrame {
        pointer: usize,
    },
    RelativeMotion {
        relative: usize,
        utime_hi: u32,
        utime_lo: u32,
        dx_unaccel: i32,
        dy_unaccel: i32,
    },
    TextInput {
        text_input: usize,
        event: text_input::Event,
    },
    DmabufMainDevice {
        feedback: usize,
        device: Option<u64>,
    },
    DmabufDone {
        feedback: usize,
    },
    KeyboardKeymap {
        keyboard: usize,
        format: u32,
        fd: i32,
        size: u32,
    },
    KeyboardEnter {
        keyboard: usize,
        serial: u32,
        surface: usize,
    },
    KeyboardLeave {
        keyboard: usize,
        serial: u32,
        surface: usize,
    },
    KeyboardKey {
        keyboard: usize,
        serial: u32,
        time: u32,
        key: u32,
        state: u32,
    },
    KeyboardModifiers {
        keyboard: usize,
        serial: u32,
        depressed: u32,
        latched: u32,
        locked: u32,
        group: u32,
    },
    KeyboardRepeatInfo {
        keyboard: usize,
        rate: i32,
        delay: i32,
    },
    /// A `wl_data_offer` has been created. The dispatcher has already attached
    /// itself to it; see [`Sink::watch`].
    DataOffer {
        device: usize,
        offer: usize,
    },
    /// One `wl_data_offer.offer` — a mime type the peer can produce.
    OfferMime {
        offer: usize,
        mime: String,
    },
    /// The clipboard changed. `offer` is zero when it was cleared.
    Selection {
        device: usize,
        offer: usize,
    },
    DragEnter {
        device: usize,
        serial: u32,
        surface: usize,
        x: i32,
        y: i32,
        offer: usize,
    },
    DragLeave {
        device: usize,
    },
    DragMotion {
        device: usize,
        time: u32,
        x: i32,
        y: i32,
    },
    DragDrop {
        device: usize,
    },
    /// A peer wants the bytes behind a format we published.
    ///
    /// **Carries an owned file descriptor.** Every path out of
    /// [`WaylandShell::process_data`] either adopts it or closes it; a leak
    /// here is one descriptor per paste, in a process that may run for days.
    SourceSend {
        source: usize,
        mime: String,
        fd: i32,
    },
    /// Another client took the selection, so our source is dead.
    SourceCancelled {
        source: usize,
    },
    /// The compositor's answer to an activation token's `commit`, which
    /// [`activation`](super::activation) takes out of the queue itself.
    ActivationDone {
        token: usize,
        value: String,
    },
}

/// Everything the C dispatcher touches.
///
/// Reached **only** through a raw pointer, never through a Rust reference held
/// by [`WaylandShell`]. That is deliberate: the dispatcher runs synchronously
/// inside `wl_display_dispatch_pending`, so if the shell held a live `&mut` to
/// this allocation at the same time the two would alias. Keeping the raw
/// pointer as the sole root means the shell's `&mut Sink` and the dispatcher's
/// exist at strictly disjoint times.
#[derive(Debug)]
pub(super) struct Sink {
    /// libwayland, so that [`watch`](Self::watch) can be called from inside the
    /// dispatcher — see that method for the event that forces it.
    lib: &'static Lib,
    /// This allocation's own address, as it came out of `Box::into_raw`.
    ///
    /// The pointer every `wl_proxy_add_dispatcher` is given, and the reason it
    /// is a stored field rather than a `ptr::from_mut(self)` at the call site:
    /// `self` there is a transient reborrow — of `Conn::sink()`'s `&mut *self.sink`,
    /// or of the dispatcher's own `&mut *user_data` — and every *later*
    /// `Conn::sink()` re-derives from the raw root, which invalidates that
    /// reborrow and everything descended from it. libwayland would then be
    /// holding pointers whose provenance is dead, and the dispatcher's
    /// `&mut *user_data` would be undefined behaviour from the second `watch`
    /// onward. Handing over the root itself is what makes each dispatcher entry
    /// a fresh, valid derivation.
    root: *mut Sink,
    /// Proxies we have attached the dispatcher to, and what they are.
    objects: Vec<(usize, ObjectKind)>,
    /// Decoded events awaiting the pump.
    pub(super) events: Vec<RawEvent>,
}

impl Sink {
    /// Allocates a sink and records its own address.
    ///
    /// Returns the raw pointer rather than the value because [`root`](Self::root)
    /// can only be filled in once the allocation has an address — which is the
    /// whole point of the field.
    pub(super) fn boxed(lib: &'static Lib) -> *mut Sink {
        let raw = Box::into_raw(Box::new(Self {
            lib,
            root: ptr::null_mut(),
            objects: Vec::new(),
            events: Vec::new(),
        }));
        // SAFETY: `raw` was just returned by `Box::into_raw`, so it is live,
        // aligned and uniquely owned; nothing else refers to the allocation
        // yet.
        unsafe { (*raw).root = raw };
        raw
    }

    fn kind_of(&self, proxy: usize) -> Option<ObjectKind> {
        self.objects
            .iter()
            .find(|(candidate, _)| *candidate == proxy)
            .map(|(_, kind)| *kind)
    }

    pub(super) fn forget(&mut self, proxy: usize) {
        self.objects.retain(|(candidate, _)| *candidate != proxy);
    }

    /// Starts routing `proxy`'s events, recording what it is.
    ///
    /// # Why this is on the sink rather than only on [`Conn`]
    ///
    /// Almost every object this backend owns is created by a request *it*
    /// sends, so the dispatcher can be attached from ordinary code with the
    /// connection in hand. `wl_data_offer` is the exception: the **compositor**
    /// creates it, with `wl_data_device.data_offer`, and then immediately sends
    /// the `wl_data_offer.offer` events listing its mime types — all inside the
    /// same `wl_display_dispatch_pending`. An offer whose dispatcher were
    /// attached afterwards, from `process_raw`, would have missed every one of
    /// them, and a clipboard offer with no mime types is a clipboard that is
    /// always empty.
    ///
    /// So the dispatcher attaches to the new object from inside itself, which
    /// is ordinary libwayland usage — `wl_proxy_add_dispatcher` is not
    /// reentrant into the client — and the reason the sink holds [`Lib`] at
    /// all.
    pub(super) fn watch(&mut self, proxy: *mut WlProxy, kind: ObjectKind) {
        if proxy.is_null() {
            return;
        }
        self.objects.push((proxy as usize, kind));
        // SAFETY: `proxy` is live on this connection and has no dispatcher yet;
        // `dispatch` matches libwayland's `wl_dispatcher_func_t`; and the
        // `*mut Sink` handed over is `self.root` — the pointer `Box::into_raw`
        // produced, *not* a reborrow of the `&mut self` this method holds, so it
        // stays valid across every later `Conn::sink()`. The allocation outlives
        // every proxy, because `WaylandShell::drop` destroys them all before
        // freeing it.
        unsafe {
            (self.lib.proxy_add_dispatcher)(proxy, dispatch, self.root.cast(), ptr::null_mut());
        }
    }
}

/// libwayland's generic event dispatcher, for every object this backend owns.
///
/// One function rather than a listener struct per interface: `wl_proxy_add_dispatcher`
/// hands over the opcode and the raw argument array, so the *only* per-interface
/// code is the generated decoder. A listener struct would instead need one
/// `extern "C" fn` per event with a hand-written C signature — dozens of
/// hand-transcribed ABIs, each silently wrong if it drifts from the XML, which
/// is exactly what the generator exists to avoid.
unsafe extern "C" fn dispatch(
    user_data: *const c_void,
    target: *mut c_void,
    opcode: u32,
    message: *const WlMessage,
    args: *mut WlArgument,
) -> c_int {
    // SAFETY: `user_data` is `Sink::root` — the pointer `Box::into_raw`
    // produced in `Sink::boxed`, which every `watch` hands over verbatim and
    // which stays live until `WaylandShell::drop`. Deriving a `&mut` from the
    // allocation's root here is what keeps it valid across the shell's own
    // `Conn::sink()` reborrows. No Rust reference to the allocation is alive at
    // this point: each one the shell takes ends with the statement that takes
    // it, none of which dispatches. So whoever makes the libwayland call that
    // reaches this function, the shell or the `wayland-e2e` scaffolding (even
    // from inside `pump`'s callback), there is no other.
    let sink = unsafe { &mut *user_data.cast::<Sink>().cast_mut() };
    let proxy = target as usize;
    let Some(kind) = sink.kind_of(proxy) else {
        // An event for an object we already destroyed. libwayland can deliver
        // one that was in flight when the destructor was sent; dropping it is
        // the documented behaviour.
        return 0;
    };
    // SAFETY (all decoders): `kind` records which interface this proxy was
    // created as, so `args` is that interface's argument array for `opcode` —
    // which is exactly the dispatcher contract. The slice exists only inside
    // this closure, and `with_dispatcher_args` lets nothing borrowed from it
    // out, so every `&CStr`/`&[u8]` field is copied into `sink` before the
    // closure storage it points into is freed.
    let decode = |args: &[WlArgument]| match kind {
        ObjectKind::Ignored => {}
        ObjectKind::Registry => {
            if let Some(event) = unsafe { wl_registry::decode_event(opcode, args) } {
                sink.events.push(match event {
                    wl_registry::Event::Global {
                        name,
                        interface,
                        version,
                    } => RawEvent::Global {
                        name,
                        interface: interface.to_string_lossy().into_owned(),
                        version,
                    },
                    wl_registry::Event::GlobalRemove { name } => RawEvent::GlobalRemove { name },
                });
            }
        }
        ObjectKind::WmBase => {
            // SAFETY: see the note above the `match`.
            if let Some(xdg_wm_base::Event::Ping { serial }) =
                unsafe { xdg_wm_base::decode_event(opcode, args) }
            {
                sink.events.push(RawEvent::Ping { serial });
            }
        }
        ObjectKind::Output => {
            // SAFETY: see the note above the `match`.
            if let Some(event) = unsafe { wl_output::decode_event(opcode, args) } {
                let raw = match event {
                    wl_output::Event::Geometry { x, y, .. } => Some(RawEvent::OutputGeometry {
                        output: proxy,
                        x,
                        y,
                    }),
                    wl_output::Event::Mode {
                        flags,
                        width,
                        height,
                        refresh,
                    } => Some(RawEvent::OutputMode {
                        output: proxy,
                        flags,
                        width,
                        height,
                        refresh,
                    }),
                    wl_output::Event::Scale { factor } => Some(RawEvent::OutputScale {
                        output: proxy,
                        factor,
                    }),
                    wl_output::Event::Name { name } => Some(RawEvent::OutputName {
                        output: proxy,
                        name: name.to_string_lossy().into_owned(),
                    }),
                    wl_output::Event::Done => Some(RawEvent::OutputDone { output: proxy }),
                    wl_output::Event::Description { .. } => None,
                };
                sink.events.extend(raw);
            }
        }
        ObjectKind::XdgOutput => {
            // SAFETY: see the note above the `match`.
            if let Some(event) = unsafe { zxdg_output_v1::decode_event(opcode, args) } {
                let raw = match event {
                    zxdg_output_v1::Event::LogicalPosition { x, y } => {
                        Some(RawEvent::XdgOutputPosition {
                            xdg_output: proxy,
                            x,
                            y,
                        })
                    }
                    zxdg_output_v1::Event::LogicalSize { width, height } => {
                        Some(RawEvent::XdgOutputSize {
                            xdg_output: proxy,
                            width,
                            height,
                        })
                    }
                    // Deprecated from version 2 in favour of `wl_output.name`,
                    // but a compositor whose `wl_output` stops short of
                    // version 4 still reports the connector only here.
                    zxdg_output_v1::Event::Name { name } => Some(RawEvent::XdgOutputName {
                        xdg_output: proxy,
                        name: name.to_string_lossy().into_owned(),
                    }),
                    // `done` is deprecated from version 3: `wl_output.done` is
                    // the atomic signal, and this backend settles on that one
                    // for every version so the two paths cannot disagree.
                    _ => None,
                };
                sink.events.extend(raw);
            }
        }
        ObjectKind::Surface => {
            // SAFETY: see the note above the `match`.
            if let Some(event) = unsafe { wl_surface::decode_event(opcode, args) } {
                let raw = match event {
                    wl_surface::Event::Enter { output } => Some(RawEvent::SurfaceEnter {
                        surface: proxy,
                        output: output as usize,
                    }),
                    wl_surface::Event::Leave { output } => Some(RawEvent::SurfaceLeave {
                        surface: proxy,
                        output: output as usize,
                    }),
                    // `preferred_buffer_scale`/`preferred_buffer_transform` are
                    // version 6; this backend binds 4 and never sees them.
                    _ => None,
                };
                sink.events.extend(raw);
            }
        }
        ObjectKind::DmabufFeedback => {
            // SAFETY: see the note above the `match`.
            if let Some(event) = unsafe { zwp_linux_dmabuf_feedback_v1::decode_event(opcode, args) }
            {
                sink.events.extend(dmabuf::decode_event(proxy, event));
            }
        }
        ObjectKind::FrameCallback => {
            // SAFETY: see the note above the `match`.
            if let Some(wl_callback::Event::Done { .. }) =
                unsafe { wl_callback::decode_event(opcode, args) }
            {
                sink.events.push(RawEvent::FrameDone { callback: proxy });
            }
        }
        ObjectKind::XdgSurface => {
            // SAFETY: see the note above the `match`.
            if let Some(xdg_surface::Event::Configure { serial }) =
                unsafe { xdg_surface::decode_event(opcode, args) }
            {
                sink.events.push(RawEvent::XdgSurfaceConfigure {
                    xdg_surface: proxy,
                    serial,
                });
            }
        }
        ObjectKind::XdgToplevel => {
            // SAFETY: see the note above the `match`.
            if let Some(event) = unsafe { xdg_toplevel::decode_event(opcode, args) } {
                let raw = match event {
                    xdg_toplevel::Event::Configure {
                        width,
                        height,
                        states,
                    } => Some(RawEvent::ToplevelConfigure {
                        toplevel: proxy,
                        width,
                        height,
                        states: decode_state_array(states),
                    }),
                    xdg_toplevel::Event::Close => Some(RawEvent::ToplevelClose { toplevel: proxy }),
                    _ => None,
                };
                sink.events.extend(raw);
            }
        }
        ObjectKind::XdgPopup => {
            // SAFETY: see the note above the `match`.
            if let Some(event) = unsafe { xdg_popup::decode_event(opcode, args) } {
                let raw = match event {
                    xdg_popup::Event::Configure { width, height, .. } => {
                        Some(RawEvent::PopupConfigure {
                            popup: proxy,
                            width,
                            height,
                        })
                    }
                    xdg_popup::Event::PopupDone => Some(RawEvent::PopupDone { popup: proxy }),
                    // `repositioned` answers `xdg_popup.reposition` with the
                    // token it was sent; the configure that follows it is what
                    // carries the new geometry, so nothing waits on this.
                    _ => None,
                };
                sink.events.extend(raw);
            }
        }
        ObjectKind::LayerSurface => {
            // SAFETY: see the note above the `match`.
            if let Some(event) = unsafe { zwlr_layer_surface_v1::decode_event(opcode, args) } {
                sink.events.push(match event {
                    zwlr_layer_surface_v1::Event::Configure {
                        serial,
                        width,
                        height,
                    } => RawEvent::LayerConfigure {
                        layer_surface: proxy,
                        serial,
                        width,
                        height,
                    },
                    zwlr_layer_surface_v1::Event::Closed => RawEvent::LayerClosed {
                        layer_surface: proxy,
                    },
                });
            }
        }
        ObjectKind::Decoration => {
            // SAFETY: see the note above the `match`.
            if let Some(zxdg_toplevel_decoration_v1::Event::Configure { mode }) =
                unsafe { zxdg_toplevel_decoration_v1::decode_event(opcode, args) }
            {
                sink.events.push(RawEvent::DecorationConfigure {
                    decoration: proxy,
                    mode,
                });
            }
        }
        ObjectKind::FractionalScale => {
            // SAFETY: see the note above the `match`.
            if let Some(wp_fractional_scale_v1::Event::PreferredScale { scale }) =
                unsafe { wp_fractional_scale_v1::decode_event(opcode, args) }
            {
                sink.events.push(RawEvent::PreferredScale {
                    object: proxy,
                    scale,
                });
            }
        }
        ObjectKind::Seat => {
            // SAFETY: see the note above the `match`.
            if let Some(wl_seat::Event::Capabilities { capabilities }) =
                unsafe { wl_seat::decode_event(opcode, args) }
            {
                sink.events.push(RawEvent::SeatCapabilities {
                    seat: proxy,
                    capabilities,
                });
            }
        }
        ObjectKind::Pointer => {
            // SAFETY: see the note above the `match`.
            if let Some(event) = unsafe { wl_pointer::decode_event(opcode, args) } {
                sink.events.extend(decode_pointer(proxy, event));
            }
        }
        ObjectKind::Keyboard => {
            // SAFETY: see the note above the `match`.
            if let Some(event) = unsafe { wl_keyboard::decode_event(opcode, args) } {
                #[cfg(feature = "wayland-e2e")]
                if matches!(
                    event,
                    wl_keyboard::Event::Key {
                        state: wl_keyboard::key_state::RELEASED,
                        ..
                    }
                ) {
                    e2e::record_key_release();
                }
                sink.events.extend(decode_keyboard(proxy, event));
            }
        }
        ObjectKind::DataDevice => {
            // SAFETY: see the note above the `match`.
            if let Some(event) = unsafe { wl_data_device::decode_event(opcode, args) } {
                // `data_offer` introduces an object the compositor created for
                // us, and its mime types follow immediately — so the dispatcher
                // has to be attached here rather than after the drain. See
                // `Sink::watch`.
                if let wl_data_device::Event::DataOffer { id } = event {
                    sink.watch(id, ObjectKind::DataOffer);
                }
                sink.events.extend(decode_data_device(proxy, event));
            }
        }
        ObjectKind::DataOffer => {
            // SAFETY: see the note above the `match`.
            if let Some(wl_data_offer::Event::Offer { mime_type }) =
                unsafe { wl_data_offer::decode_event(opcode, args) }
            {
                sink.events.push(RawEvent::OfferMime {
                    offer: proxy,
                    mime: mime_type.to_string_lossy().into_owned(),
                });
            }
            // `source_actions` and `action` report which drag action the
            // compositor settled on. This backend asks for `copy` and nothing
            // else, so there is no negotiation to observe.
        }
        ObjectKind::DataSource => {
            // SAFETY: see the note above the `match`.
            if let Some(event) = unsafe { wl_data_source::decode_event(opcode, args) } {
                let raw = match event {
                    wl_data_source::Event::Send { mime_type, fd } => Some(RawEvent::SourceSend {
                        source: proxy,
                        mime: mime_type.to_string_lossy().into_owned(),
                        fd,
                    }),
                    wl_data_source::Event::Cancelled => {
                        Some(RawEvent::SourceCancelled { source: proxy })
                    }
                    // `target`, `dnd_drop_performed`, `dnd_finished` and
                    // `action` are all drag-*source* events, and this backend
                    // starts no drags outside its own test scaffolding.
                    _ => None,
                };
                sink.events.extend(raw);
            }
        }
        ObjectKind::ActivationToken => {
            // SAFETY: see the note above the `match`.
            if let Some(xdg_activation_token_v1::Event::Done { token }) =
                unsafe { xdg_activation_token_v1::decode_event(opcode, args) }
            {
                sink.events.push(RawEvent::ActivationDone {
                    token: proxy,
                    value: token.to_string_lossy().into_owned(),
                });
            }
        }
        ObjectKind::RelativePointer => {
            // SAFETY: see the note above the `match`.
            if let Some(zwp_relative_pointer_v1::Event::RelativeMotion {
                utime_hi,
                utime_lo,
                dx_unaccel,
                dy_unaccel,
                ..
            }) = unsafe { zwp_relative_pointer_v1::decode_event(opcode, args) }
            {
                sink.events.push(RawEvent::RelativeMotion {
                    relative: proxy,
                    utime_hi,
                    utime_lo,
                    dx_unaccel,
                    dy_unaccel,
                });
            }
        }
        ObjectKind::TextInput => {
            // SAFETY: see the note above the `match`.
            if let Some(event) = unsafe { text_input::decode(opcode, args) } {
                sink.events.push(RawEvent::TextInput {
                    text_input: proxy,
                    event,
                });
            }
        }
    };
    // SAFETY: `message` and `args` are the descriptor and closure argument
    // array libwayland handed this dispatcher, unchanged while it runs.
    unsafe { ffi::with_dispatcher_args(message, args, decode) };
    0
}

/// Splits `wl_pointer`'s ten events out of the dispatcher, purely so
/// [`dispatch`] stays readable.
fn decode_pointer(proxy: usize, event: wl_pointer::Event) -> Option<RawEvent> {
    Some(match event {
        wl_pointer::Event::Enter {
            serial,
            surface,
            surface_x,
            surface_y,
        } => RawEvent::PointerEnter {
            pointer: proxy,
            serial,
            surface: surface as usize,
            x: surface_x,
            y: surface_y,
        },
        wl_pointer::Event::Leave { serial, surface } => RawEvent::PointerLeave {
            pointer: proxy,
            serial,
            surface: surface as usize,
        },
        wl_pointer::Event::Motion {
            time,
            surface_x,
            surface_y,
        } => RawEvent::PointerMotion {
            pointer: proxy,
            time,
            x: surface_x,
            y: surface_y,
        },
        wl_pointer::Event::Button {
            serial,
            time,
            button,
            state,
        } => RawEvent::PointerButton {
            pointer: proxy,
            serial,
            time,
            button,
            state,
        },
        wl_pointer::Event::Axis { time, axis, value } => RawEvent::PointerAxis {
            pointer: proxy,
            time,
            axis,
            value,
        },
        wl_pointer::Event::AxisSource { axis_source } => RawEvent::PointerAxisSource {
            pointer: proxy,
            source: axis_source,
        },
        wl_pointer::Event::AxisDiscrete { axis, discrete } => RawEvent::PointerAxisDiscrete {
            pointer: proxy,
            axis,
            discrete,
        },
        wl_pointer::Event::AxisValue120 { axis, value120 } => RawEvent::PointerAxisValue120 {
            pointer: proxy,
            axis,
            value120,
        },
        wl_pointer::Event::Frame => RawEvent::PointerFrame { pointer: proxy },
        // `axis_stop` says a kinetic scroll ended, which produces no delta and
        // nothing this seam reports; `axis_relative_direction` is version 9,
        // which this backend does not bind.
        _ => return None,
    })
}

/// Splits `wl_keyboard`'s six events out of the dispatcher; see
/// [`decode_pointer`].
fn decode_keyboard(proxy: usize, event: wl_keyboard::Event<'_>) -> Option<RawEvent> {
    Some(match event {
        wl_keyboard::Event::Keymap { format, fd, size } => RawEvent::KeyboardKeymap {
            keyboard: proxy,
            format,
            fd,
            size,
        },
        // The `keys` array lists what was already held when focus arrived. It
        // is deliberately dropped: those presses happened before this window
        // had focus, and synthesizing edges for them would make the action
        // layer fire a jump for a key the player was holding in another
        // application. `ShellEvent::Focus` already tells a consumer to treat
        // focus as a clean slate.
        wl_keyboard::Event::Enter {
            serial, surface, ..
        } => RawEvent::KeyboardEnter {
            keyboard: proxy,
            serial,
            surface: surface as usize,
        },
        wl_keyboard::Event::Leave { serial, surface } => RawEvent::KeyboardLeave {
            keyboard: proxy,
            serial,
            surface: surface as usize,
        },
        wl_keyboard::Event::Key {
            serial,
            time,
            key,
            state,
        } => RawEvent::KeyboardKey {
            keyboard: proxy,
            serial,
            time,
            key,
            state,
        },
        wl_keyboard::Event::Modifiers {
            serial,
            mods_depressed,
            mods_latched,
            mods_locked,
            group,
        } => RawEvent::KeyboardModifiers {
            keyboard: proxy,
            serial,
            depressed: mods_depressed,
            latched: mods_latched,
            locked: mods_locked,
            group,
        },
        wl_keyboard::Event::RepeatInfo { rate, delay } => RawEvent::KeyboardRepeatInfo {
            keyboard: proxy,
            rate,
            delay,
        },
    })
}

/// Splits `wl_data_device`'s six events out of the dispatcher; see
/// [`decode_pointer`].
///
/// The proxy arguments are flattened to addresses here, exactly as the pointer
/// and keyboard decoders flatten surfaces: the raw pointer must not outlive the
/// dispatcher, and an address is all `process_data` needs to find the object
/// again.
fn decode_data_device(proxy: usize, event: wl_data_device::Event) -> Option<RawEvent> {
    Some(match event {
        wl_data_device::Event::DataOffer { id } => RawEvent::DataOffer {
            device: proxy,
            offer: id as usize,
        },
        wl_data_device::Event::Selection { id } => RawEvent::Selection {
            device: proxy,
            offer: id as usize,
        },
        wl_data_device::Event::Enter {
            serial,
            surface,
            x,
            y,
            id,
        } => RawEvent::DragEnter {
            device: proxy,
            serial,
            surface: surface as usize,
            x,
            y,
            offer: id as usize,
        },
        wl_data_device::Event::Leave => RawEvent::DragLeave { device: proxy },
        wl_data_device::Event::Motion { time, x, y } => RawEvent::DragMotion {
            device: proxy,
            time,
            x,
            y,
        },
        wl_data_device::Event::Drop => RawEvent::DragDrop { device: proxy },
    })
}

/// `xdg_toplevel.configure`'s states array is a `wl_array` of native-endian
/// `uint32_t`.
pub(super) fn decode_state_array(bytes: &[u8]) -> Vec<u32> {
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|chunk| u32::from_ne_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
        .collect()
}
