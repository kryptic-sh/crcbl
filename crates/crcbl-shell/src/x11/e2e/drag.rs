//! XDND drag-and-drop source scaffolding for [`Peer`].

use core::ffi::c_char;
use core::ptr;

use super::super::ffi;
use super::super::read_wire;
use super::Peer;

/// One XDND drag this peer is driving, as the **source**.
///
/// The half of the protocol the backend does not implement and never will —
/// see `x11::xdnd` — so it is here, because a drop needs a source and there is
/// no other one on a headless display. Every field is what a file manager
/// would have: the window being dragged over, the version announced, the types
/// offered, and what the target answered.
pub(super) struct DragSource {
    /// The window the drag is over. Every message is addressed here.
    target: u32,
    /// The version announced in `XdndEnter`'s high byte.
    version: u8,
    /// The last `XdndStatus`: whether the target accepted, and with what
    /// action.
    status: Option<(bool, u32)>,
    /// How many `XdndStatus` messages have arrived.
    ///
    /// A target that answers a position with silence is a target a real source
    /// treats as busy, so "it answered every one" is a property worth counting
    /// rather than merely observing once.
    statuses: u32,
    /// The `XdndFinished`: whether the drop was taken, and the action reported.
    finished: Option<(bool, u32)>,
    /// The timestamp [`Peer::xdnd_drop`] stamped `XdndDrop` with.
    dropped_at: Option<u32>,
    /// The timestamp the target's `ConvertSelection` quoted on `XdndSelection`.
    ///
    /// Recorded rather than merely honoured, because the specification requires
    /// it to be [`dropped_at`](Self::dropped_at) and a server answers a
    /// conversion stamped `CurrentTime` just as readily — so a target that
    /// quotes the wrong time is invisible to every other assertion here. It is
    /// the last one seen: an `INCR` transfer is a single conversion followed by
    /// property deletes, not a conversion per chunk.
    pub(super) converted_at: Option<u32>,
}

impl Peer {
    // -----------------------------------------------------------------------
    // XDND, the source half
    // -----------------------------------------------------------------------

    /// The XDND version a window publishes, or `None` when it publishes none.
    ///
    /// The first thing any real source reads, and the whole of the target's
    /// opt-in: a window without `XdndAware` is never sent an `XdndEnter` by
    /// anything, so this is also how the suite checks that
    /// `WindowDesc::accept_drops` being off means *invisible to a drag* rather
    /// than merely refused.
    #[must_use]
    pub fn xdnd_version(&mut self, xid: u32) -> Option<u8> {
        let aware = self.atom("XdndAware");
        let (_, bytes) = self.property_on(xid, aware)?;
        let word = bytes.get(..4)?;
        Some(u32::from_ne_bytes([word[0], word[1], word[2], word[3]]) as u8)
    }

    /// Begins a drag over `xid`, announcing `version` and offering `types`.
    ///
    /// `payloads` is what a conversion on `XdndSelection` will be answered
    /// with, by target name — separate from `types` so a test can announce a
    /// format it then refuses to convert, and so a list longer than the three
    /// atoms `XdndEnter` carries inline can be announced through the
    /// `XdndTypeList` property, which is a branch of the target's parsing that
    /// nothing else reaches.
    pub fn xdnd_enter(
        &mut self,
        xid: u32,
        version: u8,
        types: &[&str],
        payloads: &[(&str, &[u8])],
    ) {
        self.chunk = None;
        self.begin_drag(xid, version, types, payloads);
    }

    /// As [`xdnd_enter`](Self::xdnd_enter), but answers the payload conversion
    /// with an `INCR` transfer of `chunk`-byte pieces.
    ///
    /// The same device [`own_clipboard_incrementally`](Self::own_clipboard_incrementally)
    /// uses, for the same reason: it makes a transfer that would otherwise
    /// complete inside one `pump` take a dozen of them, so a test can act while
    /// one is still in flight.
    pub fn xdnd_enter_incrementally(
        &mut self,
        xid: u32,
        version: u8,
        types: &[&str],
        payloads: &[(&str, &[u8])],
        chunk: usize,
    ) {
        self.chunk = Some(chunk.max(1));
        self.begin_drag(xid, version, types, payloads);
    }

    /// How many conversions of `XdndSelection` this peer has been asked for.
    #[must_use]
    pub const fn xdnd_conversions(&self) -> u32 {
        self.xdnd_conversions
    }

    fn begin_drag(&mut self, xid: u32, version: u8, types: &[&str], payloads: &[(&str, &[u8])]) {
        self.xdnd_offers = self.intern_offers(payloads);
        self.set_owner("XdndSelection", self.window);
        let atoms: Vec<u32> = types.iter().map(|name| self.atom(name)).collect();
        // Bit 0 of the second word says the inline three are not the whole
        // list; the property is where the rest is.
        let long = atoms.len() > 3;
        if long {
            let type_list = self.atom("XdndTypeList");
            let bytes: Vec<u8> = atoms.iter().flat_map(|atom| atom.to_ne_bytes()).collect();
            self.set_property(self.window, type_list, ffi::value::ATOM_ATOM, 32, &bytes);
        }
        self.drag = Some(DragSource {
            target: xid,
            version,
            status: None,
            statuses: 0,
            finished: None,
            dropped_at: None,
            converted_at: None,
        });
        let flags = (u32::from(version) << 24) | u32::from(long);
        let enter = self.atom("XdndEnter");
        self.send_xdnd(
            xid,
            enter,
            [
                self.window,
                flags,
                atoms.first().copied().unwrap_or(0),
                atoms.get(1).copied().unwrap_or(0),
                atoms.get(2).copied().unwrap_or(0),
            ],
        );
    }

    /// Reports the pointer at `(x, y)` in **root** coordinates.
    ///
    /// Root coordinates because that is what the protocol carries and what a
    /// source actually knows; turning them into window-relative ones is the
    /// target's job, and is the part of it worth testing.
    pub fn xdnd_position(&mut self, x: i16, y: i16) {
        let Some(target) = self.drag.as_ref().map(|drag| drag.target) else {
            return;
        };
        let action = self.atom("XdndActionCopy");
        let position = self.atom("XdndPosition");
        let time = self.last_time;
        self.send_xdnd(
            target,
            position,
            [
                self.window,
                0,
                (u32::from(x as u16) << 16) | u32::from(y as u16),
                time,
                action,
            ],
        );
    }

    /// Leaves without dropping.
    pub fn xdnd_leave(&mut self) {
        let Some(target) = self.drag.as_ref().map(|drag| drag.target) else {
            return;
        };
        let leave = self.atom("XdndLeave");
        self.send_xdnd(target, leave, [self.window, 0, 0, 0, 0]);
    }

    /// Releases the button, which is what asks the target to fetch the data.
    ///
    /// The timestamp is a real server one rather than `CurrentTime`, provoked
    /// by the zero-length property append this harness uses everywhere it needs
    /// a stamp. The specification requires the target's `ConvertSelection` to
    /// quote it, so a harness that sent `CurrentTime` would let a backend that
    /// quoted anything at all pass; [`xdnd_drop_times`](Self::xdnd_drop_times)
    /// is what actually compares the two.
    pub fn xdnd_drop(&mut self) {
        let Some(target) = self.drag.as_ref().map(|drag| drag.target) else {
            return;
        };
        let time = self.server_time();
        let drop = self.atom("XdndDrop");
        self.send_xdnd(target, drop, [self.window, 0, time, 0, 0]);
        if let Some(drag) = self.drag.as_mut() {
            drag.dropped_at = Some(time);
        }
    }

    /// The last `XdndStatus`: whether the target accepted, and the action atom.
    #[must_use]
    pub fn xdnd_status(&self) -> Option<(bool, u32)> {
        self.drag.as_ref().and_then(|drag| drag.status)
    }

    /// How many `XdndStatus` messages have come back.
    #[must_use]
    pub fn xdnd_statuses(&self) -> u32 {
        self.drag.as_ref().map_or(0, |drag| drag.statuses)
    }

    /// The `XdndFinished`: whether the drop was taken, and the action reported.
    #[must_use]
    pub fn xdnd_finished(&self) -> Option<(bool, u32)> {
        self.drag.as_ref().and_then(|drag| drag.finished)
    }

    /// The timestamp of the drop, and the one the target's `ConvertSelection`
    /// quoted — equal exactly when the target obeyed the specification.
    ///
    /// Both `None` until a drop has been sent and its conversion answered.
    ///
    /// **Reported as a pair rather than checked here**, because a server
    /// answers a conversion stamped `CurrentTime` exactly as readily as one
    /// stamped correctly — so nothing the protocol does can tell a target that
    /// quoted the wrong time from one that did not, and the comparison has to
    /// be an assertion in a test that knows both numbers.
    #[must_use]
    pub fn xdnd_drop_times(&self) -> (Option<u32>, Option<u32>) {
        self.drag
            .as_ref()
            .map_or((None, None), |drag| (drag.dropped_at, drag.converted_at))
    }

    /// The version this drag announced, so a test can state it once.
    #[must_use]
    pub fn xdnd_announced_version(&self) -> Option<u8> {
        self.drag.as_ref().map(|drag| drag.version)
    }

    /// Sends one XDND client message to the target.
    ///
    /// Mask `0`, which delivers to the client that created the window — the
    /// routing every XDND message uses, and the only one that reaches a target
    /// whose window is not selecting anything in particular.
    fn send_xdnd(&self, xid: u32, type_: u32, data: [u32; 5]) {
        let message = ffi::ClientMessageEvent {
            response_type: ffi::event::CLIENT_MESSAGE,
            format: 32,
            sequence: 0,
            window: xid,
            type_,
            data,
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

    /// Collects an `XdndStatus` or an `XdndFinished` from the target.
    pub(super) fn collect_xdnd(&mut self, raw: &[u8]) {
        let Some(event) = read_wire::<ffi::ClientMessageEvent>(raw) else {
            return;
        };
        let status = self.atom("XdndStatus");
        let finished = self.atom("XdndFinished");
        let Some(drag) = self.drag.as_mut() else {
            return;
        };
        if event.type_ == status {
            drag.statuses += 1;
            drag.status = Some((event.data[1] & 1 != 0, event.data[4]));
        } else if event.type_ == finished {
            drag.finished = Some((event.data[1] & 1 != 0, event.data[2]));
        }
    }
}
