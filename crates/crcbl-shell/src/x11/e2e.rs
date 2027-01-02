//! Test-only scaffolding: a **second X client** that plays every part of the
//! desktop the backend needs and cannot be.
//!
//! # Why this has to exist
//!
//! The Wayland end-to-end suite needed scaffolding because a Wayland surface is
//! only managed once it has a buffer, and attaching one is the renderer's job.
//! X11's version of that problem is different and, if anything, larger:
//! **almost everything the backend talks to is another program.**
//!
//! | What the suite needs to test | Who normally does it | Who does it here |
//! | --- | --- | --- |
//! | A close request | the window manager's title-bar button | `Peer::request_close` |
//! | Keyboard focus | the window manager's focus policy | `Peer::focus` |
//! | A resize the client did not ask for | the window manager, or the user | `Peer::resize` |
//! | Key, button and pointer input | a physical device | `Peer::key` etc., through `XTEST` |
//! | Something on the clipboard | any other application | `Peer::own_clipboard` |
//! | Reading *our* clipboard, including `INCR` | any other application | `Peer::read_clipboard` |
//! | Dragging a file onto a window | a file manager | `Peer::xdnd_enter` and the rest of the XDND source half |
//! | Seeing which cursor is shown | the user's eyes | `Peer::cursor_image`, through XFixes |
//!
//! Every one of those is a real X client doing a real thing over a real socket.
//! Nothing here reaches inside the shell; the peer only ever sees XIDs and
//! properties, exactly as `xterm` would.
//!
//! # Decision: one thread, cooperative servicing
//!
//! The peer is driven by `Peer::service`, which the test calls in the same
//! loop as [`Shell::pump`]. It is not a thread, and that is
//! the point: the X11 clipboard's hardest case is an owner and a requestor
//! making alternating progress, and a test that put the peer on its own thread
//! would let the operating system schedule around a bug this backend is
//! supposed to be structured to avoid. Running both in one loop means a
//! backend that blocked waiting for the peer would deadlock the test, loudly.

mod clipboard;
mod cursor;
mod drag;

pub use clipboard::MAX_PENDING_CLIPBOARD_WRITES;
pub use cursor::CursorImage;

use core::ffi::{
    CStr,
    c_char,
    c_int,
    c_void,
};
use core::ptr;
use std::collections::HashMap;
use std::time::{
    Duration,
    Instant,
};

use crcbl_core::SurfaceTarget;

use super::ffi::{
    self,
    Connection,
    Lib,
};
use super::read_wire;
use crate::{
    ShellError,
    WindowId,
};

use clipboard::{
    Incoming,
    Outgoing,
    Pull,
};
use cursor::XfixesLib;
use drag::DragSource;

/// `xcb_test_fake_input`'s event types.
mod fake {
    /// `KeyPress`.
    pub const KEY_PRESS: u8 = 2;
    /// `KeyRelease`.
    pub const KEY_RELEASE: u8 = 3;
    /// `ButtonPress`.
    pub const BUTTON_PRESS: u8 = 4;
    /// `ButtonRelease`.
    pub const BUTTON_RELEASE: u8 = 5;
    /// `MotionNotify`.
    pub const MOTION: u8 = 6;
}

/// The extra libxcb entry points only the harness needs.
///
/// Deliberately **not** in [`ffi::Lib`]: that struct is audited by use, and a
/// symbol the shipping backend never calls does not belong in it. `SetInputFocus`
/// in particular is a window manager's job and a game has no business calling
/// it.
struct TestLib {
    /// `xcb_void_cookie_t xcb_set_input_focus(xcb_connection_t *,
    /// uint8_t revert_to, xcb_window_t focus, xcb_timestamp_t time)`
    set_input_focus: unsafe extern "C" fn(*mut Connection, u8, u32, u32) -> ffi::Cookie,
    /// `xcb_void_cookie_t xcb_test_fake_input(xcb_connection_t *, uint8_t type,
    /// uint8_t detail, uint32_t time, xcb_window_t root, int16_t rootX,
    /// int16_t rootY, uint8_t deviceid)` — from libxcb-xtest.
    fake_input:
        unsafe extern "C" fn(*mut Connection, u8, u8, u32, u32, i16, i16, u8) -> ffi::Cookie,
}

unsafe extern "C" {
    fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    fn shutdown(fd: c_int, how: c_int) -> c_int;
}

/// `RTLD_NOW`.
const RTLD_NOW: c_int = 2;

/// `SHUT_RDWR`, the same value on Linux and the BSDs.
const SHUT_RDWR: c_int = 2;

/// Cuts the shell's connection the way a server that died does: the socket is
/// shut both ways under libxcb, so its next read finds it closed. The
/// descriptor stays open, and the shell's own teardown closes it.
///
/// # Errors
///
/// [`ShellError::InvalidWindow`] for a stale handle, or [`ShellError::Backend`]
/// if this is not an X11 window, if libxcb cannot be loaded, or if `shutdown`
/// fails.
pub fn sever(shell: &dyn crate::Shell, window: WindowId) -> Result<(), ShellError> {
    let SurfaceTarget::Xcb { connection, .. } = shell.surface_target(window)? else {
        return Err(ShellError::Backend(
            "not an X11 window; this helper is only for the X11 backend".to_string(),
        ));
    };
    let lib = ffi::load().map_err(|detail| ShellError::Backend(detail.to_string()))?;
    // SAFETY: the connection belongs to the shell and is live while it is
    // borrowed; `shutdown` changes the socket's state and frees nothing.
    let severed = unsafe {
        shutdown(
            (lib.get_file_descriptor)(connection.as_ptr().cast()),
            SHUT_RDWR,
        )
    };
    if severed != 0 {
        return Err(ShellError::Backend(format!(
            "shutdown failed: {}",
            std::io::Error::last_os_error()
        )));
    }
    Ok(())
}

fn load_test_lib() -> Option<TestLib> {
    // SAFETY: both are NUL-terminated literals and `RTLD_NOW` is valid.
    let (xcb, xtest) = unsafe {
        (
            dlopen(c"libxcb.so.1".as_ptr(), RTLD_NOW),
            dlopen(c"libxcb-xtest.so.0".as_ptr(), RTLD_NOW),
        )
    };
    if xcb.is_null() || xtest.is_null() {
        return None;
    }
    // SAFETY: both handles are live, the names are NUL-terminated literals, and
    // the asserted signatures are the ones `xcb/xproto.h` and `xcb/xtest.h`
    // declare.
    unsafe {
        let focus = dlsym(xcb, c"xcb_set_input_focus".as_ptr());
        let input = dlsym(xtest, c"xcb_test_fake_input".as_ptr());
        if focus.is_null() || input.is_null() {
            return None;
        }
        Some(TestLib {
            set_input_focus: core::mem::transmute::<
                *mut c_void,
                unsafe extern "C" fn(*mut Connection, u8, u32, u32) -> ffi::Cookie,
            >(focus),
            fake_input: core::mem::transmute::<
                *mut c_void,
                unsafe extern "C" fn(
                    *mut Connection,
                    u8,
                    u8,
                    u32,
                    u32,
                    i16,
                    i16,
                    u8,
                ) -> ffi::Cookie,
            >(input),
        })
    }
}

/// The most events one [`Shell::pump`](crate::Shell::pump) of the X11 backend
/// will interpret, re-exported so a test can send more than that without
/// guessing the number.
///
/// A burst past it is the one case where the connection's descriptor stops
/// being the whole truth about what is pending — see
/// [`burst`](Peer::burst).
pub const MAX_EVENTS_PER_PUMP: usize = super::input::MAX_EVENTS_PER_PUMP;

/// One payload the peer is offering on the clipboard.
struct Offer {
    target: u32,
    bytes: Vec<u8>,
}

/// A second X client, on its own connection.
pub struct Peer {
    lib: &'static Lib,
    test: TestLib,
    connection: *mut Connection,
    root: u32,
    window: u32,
    atoms: HashMap<String, u32>,
    offers: Vec<Offer>,
    /// What this peer is offering on `XdndSelection`, kept apart from the
    /// clipboard's [`offers`](Self::offers).
    ///
    /// Two selections, two offer lists: a test that drags a file while the
    /// clipboard holds text must not have one conversion answered out of the
    /// other's payload, which is exactly the mix-up the backend's own routing
    /// is written to avoid.
    xdnd_offers: Vec<Offer>,
    /// The drag being driven, if any.
    drag: Option<DragSource>,
    /// How many `SelectionRequest`s have arrived on `XdndSelection`.
    ///
    /// The signal that a target has *started* fetching a drop's payload, which
    /// is otherwise invisible from outside the shell — and the only thing a
    /// test can wait for when what it wants to interrupt is a transfer already
    /// under way.
    xdnd_conversions: u32,
    outgoing: Vec<Outgoing>,
    incoming: Incoming,
    /// `INCR` transfers this peer is pulling, keyed by the property each one
    /// arrives in. See [`Pull`].
    pulls: Vec<Pull>,
    /// How many `PropertyNotify` events have been handled.
    ///
    /// **What [`server_time`](Self::server_time) waits on**, rather than the
    /// timestamp changing. X11 timestamps are milliseconds, so two appends
    /// inside one millisecond are answered with the same number — and a wait
    /// for a *different* value then never ends, because only one append was
    /// sent and no further event is coming. Counting the answers asks the
    /// question that was meant: has this append been answered yet.
    property_notifies: u64,
    /// The most recent server timestamp any event has carried.
    ///
    /// X11 has no "what time is it" request, so the only way to hold a valid
    /// timestamp is to keep the last one the server sent. See
    /// [`server_time`](Self::server_time).
    last_time: u32,
    /// libxcb-xfixes, once [`cursor_image`](Self::cursor_image) has loaded it
    /// and told the server which XFixes version this connection speaks.
    xfixes: Option<XfixesLib>,
    /// Bytes per `INCR` chunk when the peer owns the clipboard.
    ///
    /// Deliberately settable and deliberately tiny by default when
    /// [`own_clipboard_incrementally`](Self::own_clipboard_incrementally) is
    /// used: a real peer only uses `INCR` above the server's request limit
    /// (~256 KiB), so a test that waited for that would be slow *and* would
    /// exercise the chunking exactly once. Forcing three-byte chunks makes the
    /// state machine run its whole length in milliseconds.
    chunk: Option<usize>,
}

impl core::fmt::Debug for Peer {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Peer")
            .field("window", &self.window)
            .field("offers", &self.offers.len())
            .field("outgoing", &self.outgoing.len())
            .finish()
    }
}

impl Peer {
    /// Connects a second client to the same display.
    ///
    /// `None` when libxcb-xtest is missing or the server refuses — both of
    /// which the harness turns into a skipped run with a message rather than a
    /// mysterious failure.
    #[must_use]
    pub fn new() -> Option<Self> {
        let lib = ffi::load().ok()?;
        let test = load_test_lib()?;
        // SAFETY: a null display name means "read `DISPLAY`".
        let connection = unsafe { (lib.connect)(ptr::null(), ptr::null_mut()) };
        if connection.is_null() {
            return None;
        }
        // SAFETY: the connection is live whether or not it has an error.
        if unsafe { (lib.connection_has_error)(connection) } != 0 {
            // SAFETY: released exactly once.
            unsafe { (lib.disconnect)(connection) };
            return None;
        }
        // SAFETY: the connection is live and error-free, so the setup reply and
        // its first screen are present and owned by libxcb.
        let root = unsafe {
            let setup = (lib.get_setup)(connection);
            let iterator = (lib.setup_roots_iterator)(setup);
            if iterator.data.is_null() {
                (lib.disconnect)(connection);
                return None;
            }
            (*iterator.data).root
        };

        // An unmapped 1×1 window is all a selection needs: ICCCM requires an
        // owner to be a window, not a visible one.
        let window = {
            // SAFETY: the connection is live.
            let id = unsafe { (lib.generate_id)(connection) };
            let values = [ffi::event_mask::PROPERTY_CHANGE];
            // SAFETY: the connection is live, `id` is fresh, the parent is the
            // screen's root, and the value list has exactly the one word the
            // `EVENT_MASK` bit declares.
            unsafe {
                (lib.create_window)(
                    connection,
                    0,
                    id,
                    root,
                    0,
                    0,
                    1,
                    1,
                    0,
                    ffi::value::INPUT_OUTPUT,
                    0,
                    ffi::cw::EVENT_MASK,
                    values.as_ptr().cast::<c_void>(),
                );
                (lib.flush)(connection);
            }
            id
        };

        Some(Self {
            lib,
            test,
            connection,
            root,
            window,
            atoms: HashMap::new(),
            offers: Vec::new(),
            xdnd_offers: Vec::new(),
            drag: None,
            xdnd_conversions: 0,
            outgoing: Vec::new(),
            incoming: Incoming::default(),
            pulls: Vec::new(),
            property_notifies: 0,
            last_time: 0,
            xfixes: None,
            chunk: None,
        })
    }

    /// Interns an atom, caching it.
    pub fn atom(&mut self, name: &str) -> u32 {
        if let Some(atom) = self.atoms.get(name) {
            return *atom;
        }
        // SAFETY: the connection is live and `name` outlives the call.
        let atom = unsafe {
            let cookie = (self.lib.intern_atom)(
                self.connection,
                0,
                u16::try_from(name.len()).unwrap_or(u16::MAX),
                name.as_ptr().cast::<c_char>(),
            );
            let reply = (self.lib.intern_atom_reply)(self.connection, cookie, ptr::null_mut());
            if reply.is_null() {
                0
            } else {
                let value = (*reply).atom;
                ffi::free_reply(reply);
                value
            }
        };
        self.atoms.insert(name.to_string(), atom);
        atom
    }

    fn flush(&self) {
        // SAFETY: the connection is live.
        unsafe { (self.lib.flush)(self.connection) };
    }

    /// Gives a window keyboard focus.
    ///
    /// **Under bare `Xvfb` nothing else ever will.** With no window manager the
    /// input focus stays at its default of `PointerRoot`, so key events follow
    /// the pointer rather than any window, and a test that just sent keystrokes
    /// would watch them go nowhere. This is the window manager's focus policy,
    /// in one call.
    pub fn focus(&self, xid: u32) {
        /// `RevertToParent`.
        const REVERT_TO_PARENT: u8 = 2;
        // SAFETY: the connection is live and `xid` is a window on this display.
        unsafe {
            (self.test.set_input_focus)(
                self.connection,
                REVERT_TO_PARENT,
                xid,
                ffi::value::CURRENT_TIME,
            );
        }
        self.flush();
    }

    /// The server's current time, as close as X11 lets a client get to it.
    ///
    /// **There is no request that asks.** The only timestamps a client holds
    /// are the ones events carried, so the standard idiom — the one every
    /// toolkit uses, and the one this backend's own selection code uses — is to
    /// append *nothing* to a property and read the time off the
    /// `PropertyNotify` that provokes. The append is a no-op on the property;
    /// the event is the whole point.
    ///
    /// Why the harness needs one: `_NET_ACTIVE_WINDOW` carries the timestamp of
    /// the user action that asked for the activation, and a window manager
    /// compares it against the last input it saw. `CurrentTime` is zero, which
    /// is *older than everything*, so once any test in this suite had synthesised
    /// a keystroke `openbox` read every later activation request as stale and
    /// refused it — and every focus-needing test from that point in the run
    /// onwards timed out, while each passed on its own.
    ///
    /// **Bounded by a deadline, not by a turn count, and it waits for the
    /// append's own answer.** `service` does not block, so a fixed number of
    /// turns is spent in microseconds and bounds nothing: under load this
    /// returned before the `PropertyNotify` arrived and handed back the initial
    /// `last_time` of zero, which *is* `CurrentTime` — the one answer this
    /// function exists to avoid, returned silently while every assertion still
    /// passed. Measured 2026-08-31: one failure in twelve runs of the XDND drop
    /// test with the machine busy, none in twelve with it idle.
    ///
    /// It waits on [`property_notifies`](Self::property_notifies) rather than
    /// on the timestamp changing, because two appends inside one millisecond
    /// are answered with the same number and a wait for a different one would
    /// never end.
    fn server_time(&mut self) -> u32 {
        /// Long enough for a server on a loaded machine; a local X socket
        /// answers in microseconds, so this is never waited out in practice.
        const DEADLINE: Duration = Duration::from_secs(2);

        let stamp = self.atom("CRCBL_E2E_TIME");
        let answered = self.property_notifies;
        // SAFETY: the connection and window are live. Appending zero elements
        // is well-defined and leaves the property's value untouched.
        unsafe {
            (self.lib.change_property)(
                self.connection,
                ffi::value::PROP_MODE_APPEND,
                self.window,
                stamp,
                ffi::value::ATOM_STRING,
                8,
                0,
                ptr::null(),
            );
        }
        self.flush();
        let started = Instant::now();
        while self.property_notifies == answered {
            assert!(
                started.elapsed() < DEADLINE,
                "the X server did not answer a property append with a \
                 PropertyNotify within {DEADLINE:?}; without one every \
                 timestamp this harness sends would be CurrentTime, which is \
                 older than everything"
            );
            self.service();
        }
        self.last_time
    }

    /// Asks the **window manager** to focus a window, as a pager does.
    ///
    /// The counterpart to [`focus`](Self::focus), and the one to use when a
    /// window manager is running: it owns the input focus, so a client that
    /// calls `SetInputFocus` itself is overruled the moment the manager sees
    /// the `FocusIn` and applies its own policy. `_NET_ACTIVE_WINDOW` is the
    /// EWMH request that *asks* rather than takes, so nothing has to be won.
    ///
    /// `data[0]` is the source indication: `2` means a pager, which is the
    /// value a window manager honours unconditionally. `1` means an ordinary
    /// application asking to raise itself, which is exactly what focus-stealing
    /// prevention exists to refuse.
    pub fn activate(&mut self, xid: u32) {
        let active = self.atom("_NET_ACTIVE_WINDOW");
        let time = self.server_time();
        /// `SubstructureNotify | SubstructureRedirect`, the masks a window
        /// manager selects on the root.
        const SUBSTRUCTURE: u32 = (1 << 19) | (1 << 20);
        /// EWMH source indication: a pager.
        const SOURCE_PAGER: u32 = 2;
        let message = ffi::ClientMessageEvent {
            response_type: ffi::event::CLIENT_MESSAGE,
            format: 32,
            sequence: 0,
            window: xid,
            type_: active,
            data: [SOURCE_PAGER, time, 0, 0, 0],
        };
        // SAFETY: the connection and root are live, and `SendEvent` reads
        // exactly the 32 bytes a `ClientMessageEvent` is.
        unsafe {
            (self.lib.send_event)(
                self.connection,
                0,
                self.root,
                SUBSTRUCTURE,
                ptr::from_ref(&message).cast::<c_char>(),
            );
        }
        self.flush();
    }

    /// Sends `WM_DELETE_WINDOW`, exactly as a window manager's close button
    /// does.
    pub fn request_close(&mut self, xid: u32) {
        let protocols = self.atom("WM_PROTOCOLS");
        let delete = self.atom("WM_DELETE_WINDOW");
        let message = ffi::ClientMessageEvent {
            response_type: ffi::event::CLIENT_MESSAGE,
            format: 32,
            sequence: 0,
            window: xid,
            type_: protocols,
            data: [delete, ffi::value::CURRENT_TIME, 0, 0, 0],
        };
        // SAFETY: the connection and window are live, and `SendEvent` reads
        // exactly the 32 bytes a `ClientMessageEvent` is.
        unsafe {
            (self.lib.send_event)(
                self.connection,
                0,
                xid,
                0,
                ptr::from_ref(&message).cast::<c_char>(),
            );
        }
        self.flush();
    }

    /// Sends `count` client messages straight at `xid`'s client.
    ///
    /// The one thing a test cannot produce from inside the shell: **more
    /// events than one `pump` will interpret**. `SendEvent` with an empty
    /// event mask delivers to the client that created the window whatever it
    /// selected for, so `count` is exactly how many events that client's
    /// connection receives.
    ///
    /// The message type is this harness's own atom, which nothing handles: the
    /// backend reads the type, finds it is not `WM_PROTOCOLS`, and drops it.
    /// The burst is therefore silent — it moves the event *count* without
    /// adding a single [`ShellEvent`](crate::ShellEvent) to whatever the test
    /// is really asserting on.
    pub fn burst(&mut self, xid: u32, count: usize) {
        let flood = self.atom("CRCBL_E2E_BURST");
        let message = ffi::ClientMessageEvent {
            response_type: ffi::event::CLIENT_MESSAGE,
            format: 32,
            sequence: 0,
            window: xid,
            type_: flood,
            data: [0; 5],
        };
        for _ in 0..count {
            // SAFETY: the connection and window are live, and `SendEvent` reads
            // exactly the 32 bytes a `ClientMessageEvent` is.
            unsafe {
                (self.lib.send_event)(
                    self.connection,
                    0,
                    xid,
                    0,
                    ptr::from_ref(&message).cast::<c_char>(),
                );
            }
        }
        self.flush();
        // A flush only hands the requests to the socket. A **round trip** is
        // what makes the server have executed them: it answers this connection
        // in request order, so a reply to something sent afterwards cannot
        // arrive until every message above has been delivered. Without it the
        // caller would be racing the server for its own burst.
        let _ = self.window_origin(xid);
    }

    /// Where someone else's window sits on the screen.
    ///
    /// **A window is at the origin only when nothing is managing it.** With no
    /// window manager the backend's window is placed at `0,0` and stays there,
    /// so a test could aim `XTEST` at a screen coordinate and know it was
    /// inside. A window manager places the window wherever its policy says —
    /// `openbox` centres it — and the same coordinate then lands on the root,
    /// where a click reaches nobody and the test waits out its deadline for
    /// events that were delivered somewhere else.
    ///
    /// `None` if the window has gone away between the caller reading its XID
    /// and this call.
    #[must_use]
    pub fn window_origin(&self, xid: u32) -> Option<(i16, i16)> {
        // SAFETY: the connection is live, `xid` names a window on this display
        // and the root always exists; a null error pointer discards the error
        // and a null reply is handled below.
        let reply = unsafe {
            let cookie = (self.lib.translate_coordinates)(self.connection, xid, self.root, 0, 0);
            (self.lib.translate_coordinates_reply)(self.connection, cookie, ptr::null_mut())
        };
        if reply.is_null() {
            return None;
        }
        // SAFETY: `reply` is a live reply this call owns.
        let origin = unsafe { ((*reply).dst_x, (*reply).dst_y) };
        // SAFETY: freed exactly once.
        unsafe { ffi::free_reply(reply) };
        Some(origin)
    }

    /// The window's parent, or `None` if the server answered with an error.
    ///
    /// **What a test uses it for: telling "not managed" from "not managed
    /// *yet*".** A reparenting window manager puts a client window inside a
    /// frame, so a window whose parent is still the root has not been placed —
    /// and until it has been,
    /// [`window_origin`](Self::window_origin) answers `(0, 0)`, which is
    /// indistinguishable from the legitimate unmanaged answer. A test that
    /// reads the origin in that window computes a screen coordinate that is
    /// really a window-relative one, and the failure lands somewhere else
    /// entirely.
    #[must_use]
    /// The connection's error code, or [`None`] while it is healthy.
    ///
    /// **Every other query here answers [`None`] for two different reasons** —
    /// the server said no, and the connection is no longer able to ask — and a
    /// caller polling until one of them turns [`Some`] cannot tell "not yet"
    /// from "never again". A shut connection answers `None` forever, so such a
    /// poll runs to its deadline and then reports the thing it was waiting for
    /// as the thing that failed, which is a false diagnosis rather than a slow
    /// one. Callers that wait ask this first.
    pub fn connection_error(&self) -> Option<i32> {
        // SAFETY: the connection is live whether or not it carries an error.
        let code = unsafe { (self.lib.connection_has_error)(self.connection) };
        (code != 0).then_some(code)
    }

    pub fn window_parent(&self, xid: u32) -> Option<u32> {
        // SAFETY: the connection and window are live; a null error pointer
        // discards the error and a null reply is handled below.
        let reply = unsafe {
            let cookie = (self.lib.query_tree)(self.connection, xid);
            (self.lib.query_tree_reply)(self.connection, cookie, ptr::null_mut())
        };
        if reply.is_null() {
            return None;
        }
        // SAFETY: `reply` is a live reply this call owns.
        let parent = unsafe { (*reply).parent };
        // SAFETY: freed exactly once.
        unsafe { ffi::free_reply(reply) };
        Some(parent)
    }

    /// Resizes someone else's window, as a window manager or a user drag would.
    pub fn resize(&self, xid: u32, width: u32, height: u32) {
        let values = [width, height];
        // SAFETY: the connection and window are live, and the value list has
        // exactly the two words the `WIDTH | HEIGHT` mask declares.
        unsafe {
            (self.lib.configure_window)(
                self.connection,
                xid,
                ffi::config_window::WIDTH | ffi::config_window::HEIGHT,
                values.as_ptr().cast::<c_void>(),
            );
        }
        self.flush();
    }

    /// Moves someone else's window to `(x, y)` on the root, as a window
    /// manager or a user drag would. Coordinates are `INT16` on the wire and
    /// travel sign-extended in the value list's 32-bit words.
    pub fn place(&self, xid: u32, x: i16, y: i16) {
        let values = [i32::from(x).cast_unsigned(), i32::from(y).cast_unsigned()];
        // SAFETY: the connection and window are live, and the value list has
        // exactly the two words the `X | Y` mask declares.
        unsafe {
            (self.lib.configure_window)(
                self.connection,
                xid,
                ffi::config_window::X | ffi::config_window::Y,
                values.as_ptr().cast::<c_void>(),
            );
        }
        self.flush();
    }

    /// Synthesizes a key press or release through `XTEST`.
    ///
    /// A *real* event: the server generates it as though a device had, so it
    /// goes through the same focus routing, the same XKB state and the same
    /// auto-repeat machinery as a physical keyboard. `keycode` is the X11 one,
    /// which is the evdev code plus eight.
    pub fn key(&self, keycode: u8, pressed: bool) {
        self.fake(
            if pressed {
                fake::KEY_PRESS
            } else {
                fake::KEY_RELEASE
            },
            keycode,
            0,
            0,
        );
    }

    /// Synthesizes a pointer button. `1` is left, `2` is middle, `3` is right,
    /// `4`–`7` are the wheel.
    pub fn button(&self, button: u8, pressed: bool) {
        self.fake(
            if pressed {
                fake::BUTTON_PRESS
            } else {
                fake::BUTTON_RELEASE
            },
            button,
            0,
            0,
        );
    }

    /// Moves the pointer to an absolute position on the root window.
    pub fn motion(&self, x: i16, y: i16) {
        self.fake(fake::MOTION, 0, x, y);
    }

    /// Moves the pointer by an offset from wherever it is.
    pub fn nudge(&self, dx: i16, dy: i16) {
        /// `MotionNotify`'s `detail`: the coordinates are an offset.
        const RELATIVE: u8 = 1;
        self.fake(fake::MOTION, RELATIVE, dx, dy);
    }

    fn fake(&self, kind: u8, detail: u8, x: i16, y: i16) {
        // SAFETY: the connection and root are live. Device `0` is the
        // `XTestFakeInput` default, which the server maps to the core device.
        unsafe {
            (self.test.fake_input)(
                self.connection,
                kind,
                detail,
                ffi::value::CURRENT_TIME,
                self.root,
                x,
                y,
                0,
            );
        }
        self.flush();
    }

    /// Interns each target name and copies each payload.
    fn intern_offers(&mut self, payloads: &[(&str, &[u8])]) -> Vec<Offer> {
        payloads
            .iter()
            .map(|(name, bytes)| Offer {
                target: self.atom(name),
                bytes: (*bytes).to_vec(),
            })
            .collect()
    }

    /// Takes or releases `CLIPBOARD`, and **does not return until the server
    /// has done it**.
    ///
    /// The barrier is the point, and it is a protocol guarantee rather than a
    /// wait: X11 processes one client's requests strictly in order, so a
    /// `GetSelectionOwner` *reply* on this connection proves the
    /// `SetSelectionOwner` before it has already taken effect.
    ///
    /// Without it every clipboard test here is a race between two connections.
    /// The shell asks `GetSelectionOwner` from its own connection the moment
    /// [`Shell::clipboard_request`](crate::Shell::clipboard_request) is called,
    /// and the server is under no obligation to have read this one's socket
    /// first — so a claim that has been *sent* but not yet *processed* reads
    /// back as an unowned clipboard, and the shell correctly answers
    /// [`Empty`](crate::ClipboardContent::Empty) to a test expecting the
    /// payload. Pumping first does not help: pumping drives the shell, and this
    /// request is not the shell's.
    fn set_owner(&mut self, selection: &str, owner: u32) {
        let clipboard = self.atom(selection);
        // SAFETY: the connection is live, and `owner` is this peer's own window
        // or `XCB_NONE`.
        unsafe {
            (self.lib.set_selection_owner)(
                self.connection,
                owner,
                clipboard,
                ffi::value::CURRENT_TIME,
            );
        }
        self.flush();
        // SAFETY: the connection is live; a null error pointer discards the
        // error and a null reply is handled below.
        let reply = unsafe {
            let cookie = (self.lib.get_selection_owner)(self.connection, clipboard);
            (self.lib.get_selection_owner_reply)(self.connection, cookie, ptr::null_mut())
        };
        assert!(
            !reply.is_null(),
            "the X server did not answer GetSelectionOwner"
        );
        // SAFETY: `reply` is a live reply this call owns.
        let settled = unsafe { (*reply).owner };
        // SAFETY: freed exactly once.
        unsafe { ffi::free_reply(reply) };
        assert_eq!(
            settled, owner,
            "the server did not accept the peer's SetSelectionOwner"
        );
    }

    /// Drains the peer's connection and answers whatever arrived.
    ///
    /// Call this in the same loop as [`Shell::pump`](crate::Shell::pump); see
    /// the [module docs](self) for why it is not a thread.
    pub fn service(&mut self) {
        loop {
            // SAFETY: the connection is live; the event is `malloc`'d and this
            // call owns it.
            let event = unsafe { (self.lib.poll_for_event)(self.connection) };
            if event.is_null() {
                return;
            }
            // SAFETY: every X11 event is at least 32 bytes.
            let bytes = unsafe { core::slice::from_raw_parts(event.cast::<u8>(), 32).to_vec() };
            // SAFETY: freed exactly once.
            unsafe { ffi::free_reply(event) };
            self.handle(&bytes);
        }
    }

    fn handle(&mut self, raw: &[u8]) {
        match raw[0] & 0x7f {
            ffi::event::SELECTION_REQUEST => self.answer_request(raw),
            ffi::event::SELECTION_NOTIFY => self.collect_notify(raw),
            ffi::event::PROPERTY_NOTIFY => self.property(raw),
            ffi::event::CLIENT_MESSAGE => self.collect_xdnd(raw),
            ffi::event::SELECTION_CLEAR => {
                let cleared =
                    read_wire::<ffi::SelectionClearEvent>(raw).map_or(0, |event| event.selection);
                if cleared == self.atom("XdndSelection") {
                    self.xdnd_offers.clear();
                } else {
                    self.offers.clear();
                }
                self.outgoing.clear();
            }
            _ => {}
        }
    }

    fn set_property(&self, window: u32, property: u32, type_: u32, format: u8, data: &[u8]) {
        let elements = if format == 32 {
            data.len() / 4
        } else {
            data.len()
        };
        // SAFETY: the connection and window are live, and `data` outlives the
        // call — libxcb copies it into its request buffer before returning.
        unsafe {
            (self.lib.change_property)(
                self.connection,
                ffi::value::PROP_MODE_REPLACE,
                window,
                property,
                type_,
                format,
                u32::try_from(elements).unwrap_or(u32::MAX),
                data.as_ptr().cast::<c_void>(),
            );
        }
    }

    /// The screen's root window, which is where a desktop's own properties
    /// live — `_NET_CLIENT_LIST`, `_NET_ACTIVE_WINDOW`, `_NET_SUPPORTING_WM_CHECK`.
    #[must_use]
    pub const fn root(&self) -> u32 {
        self.root
    }

    /// Reads a property on **someone else's** window.
    ///
    /// How the suite checks that a title, a `WM_CLASS` or a `WM_NORMAL_HINTS`
    /// actually reached the server, rather than that the backend believes it
    /// sent one. A window manager would read exactly these bytes.
    #[must_use]
    pub fn window_property(&mut self, xid: u32, name: &str) -> Option<Vec<u8>> {
        let property = self.atom(name);
        self.property_on(xid, property).map(|(_, bytes)| bytes)
    }

    /// How deep [`find_window`](Self::find_window) descends before giving up.
    ///
    /// A reparenting window manager puts the client window under a frame, so
    /// the walk has to go at least one level past the root to see a managed
    /// window at all. The bound exists so a pathological tree cannot make the
    /// harness walk it forever.
    const FIND_WINDOW_MAX_DEPTH: usize = 4;

    /// Finds a window by the instance half of its `WM_CLASS`.
    ///
    /// How the harness closes the sandbox cleanly instead of SIGTERMing it: a
    /// `WM_DELETE_WINDOW` has to name the client's window, and that XID is the
    /// backend's to know, not the harness's. So this walks the tree from the
    /// root, reading each window's `WM_CLASS` until one matches — the same read
    /// a desktop environment makes to match a window to its `.desktop` file.
    ///
    /// The walk descends: a reparenting window manager puts the client window
    /// under a frame, so the root's children are frames and the client windows
    /// are their children. Bounded by `FIND_WINDOW_MAX_DEPTH` (private, so not
    /// linkable), and `None` when nothing matches or the server answers with an
    /// error.
    #[must_use]
    pub fn find_window(&mut self, wm_class: &str) -> Option<u32> {
        self.find_window_at(self.root, wm_class, 0)
    }

    fn find_window_at(&mut self, xid: u32, wm_class: &str, depth: usize) -> Option<u32> {
        if depth > Self::FIND_WINDOW_MAX_DEPTH {
            return None;
        }
        // SAFETY: the connection and window are live; a null error pointer
        // discards the error and a null reply is handled below.
        let reply = unsafe {
            let cookie = (self.lib.query_tree)(self.connection, xid);
            (self.lib.query_tree_reply)(self.connection, cookie, ptr::null_mut())
        };
        if reply.is_null() {
            return None;
        }
        // The children live inside the reply's allocation, so they are copied
        // out before the reply is freed below.
        let mut children = Vec::new();
        // SAFETY: `reply` is a live reply this call owns, and libxcb guarantees
        // `query_tree_children_length` readable windows at
        // `query_tree_children`.
        unsafe {
            let list = (self.lib.query_tree_children)(reply);
            let length = (self.lib.query_tree_children_length)(reply);
            if length > 0 && !list.is_null() {
                children.extend_from_slice(core::slice::from_raw_parts(list, length as usize));
            }
        }
        // SAFETY: freed exactly once.
        unsafe { ffi::free_reply(reply) };

        for child in children {
            if self
                .window_property(child, "WM_CLASS")
                .is_some_and(|bytes| wm_class_instance_is(&bytes, wm_class))
            {
                return Some(child);
            }
            if let Some(found) = self.find_window_at(child, wm_class, depth + 1) {
                return Some(found);
            }
        }
        None
    }

    /// Reads any window's property, in full.
    fn property_on(&self, xid: u32, property: u32) -> Option<(u32, Vec<u8>)> {
        // SAFETY: the connection and window are live; `0` is `AnyPropertyType`
        // and a null error pointer discards the error.
        let reply = unsafe {
            let cookie = (self.lib.get_property)(self.connection, 0, xid, property, 0, 0, 1 << 20);
            (self.lib.get_property_reply)(self.connection, cookie, ptr::null_mut())
        };
        if reply.is_null() {
            return None;
        }
        // SAFETY: `reply` is a live reply this call owns, and libxcb guarantees
        // `get_property_value_length` readable bytes at `get_property_value`.
        let answer = unsafe {
            let type_ = (*reply).type_;
            let length = (self.lib.get_property_value_length)(reply);
            let data = (self.lib.get_property_value)(reply);
            let bytes = if length > 0 && !data.is_null() {
                core::slice::from_raw_parts(data.cast::<u8>(), length as usize).to_vec()
            } else {
                Vec::new()
            };
            (type_ == 0)
                .then_some(())
                .map_or(Some((type_, bytes)), |()| None)
        };
        // SAFETY: freed exactly once.
        unsafe { ffi::free_reply(reply) };
        answer
    }
}

impl Drop for Peer {
    fn drop(&mut self) {
        // SAFETY: the connection and window are live, and each is released
        // exactly once.
        unsafe {
            (self.lib.destroy_window)(self.connection, self.window);
            (self.lib.flush)(self.connection);
            (self.lib.disconnect)(self.connection);
        }
    }
}

/// The name a harness prints when [`Peer::new`] fails.
pub const MISSING_XTEST: &CStr = c"libxcb-xtest is required by the X11 e2e harness";

/// Whether a `WM_CLASS` value has `instance` as its first NUL-terminated
/// segment.
///
/// `WM_CLASS` is two NUL-terminated strings — `"instance\0class\0"` — and a
/// desktop matches the first one against its `.desktop` files, which is the
/// half [`Peer::find_window`] compares. A value without a terminator is
/// malformed and matches nothing.
#[must_use]
fn wm_class_instance_is(bytes: &[u8], instance: &str) -> bool {
    CStr::from_bytes_until_nul(bytes).is_ok_and(|class| class.to_bytes() == instance.as_bytes())
}
