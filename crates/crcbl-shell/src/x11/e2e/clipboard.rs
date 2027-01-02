//! Clipboard ownership, reading, and `INCR` selection transfers for [`Peer`].

use core::ffi::{
    c_char,
    c_void,
};
use core::ptr;

use super::super::ffi;
use super::super::read_wire;
use super::{
    Offer,
    Peer,
};

/// The most `INCR` clipboard transfers one selection may be feeding at once.
///
/// The backend's bound, re-exported: the module that owns it is crate-private,
/// and a test that spelled the number instead would go on passing against a cap
/// that had moved. See `linux::transfer::PENDING_WRITES_CAPACITY` for why there
/// is one and why the **newest** conversion past it is the one refused.
pub const MAX_PENDING_CLIPBOARD_WRITES: usize = crate::linux::transfer::PENDING_WRITES_CAPACITY;

/// An `INCR` transfer the peer is feeding to the shell.
pub(super) struct Outgoing {
    requestor: u32,
    property: u32,
    target: u32,
    bytes: Vec<u8>,
    offset: usize,
    chunk: usize,
    terminated: bool,
}

/// An `INCR` transfer this peer is pulling out of one of its own properties.
///
/// [`Incoming`] covers the one transfer an ordinary conversion starts. A
/// `MULTIPLE` starts one per pair, all on this window at the same time, so
/// those are tracked by property atom instead of by "the read that is
/// outstanding".
pub(super) struct Pull {
    property: u32,
    bytes: Vec<u8>,
    done: bool,
}

/// What [`Peer::read_clipboard`] has got to.
#[derive(Debug, Default)]
pub(super) struct Incoming {
    active: bool,
    incremental: bool,
    bytes: Vec<u8>,
    done: Option<Option<Vec<u8>>>,
}

impl Peer {
    /// Takes the `CLIPBOARD` selection, offering `payloads` by target name.
    pub fn own_clipboard(&mut self, payloads: &[(&str, &[u8])]) {
        self.chunk = None;
        self.claim(payloads);
    }

    /// As [`own_clipboard`](Self::own_clipboard), but answers every conversion
    /// with an `INCR` transfer of `chunk`-byte pieces.
    ///
    /// The only way to exercise the receiving state machine in a test that
    /// finishes quickly.
    pub fn own_clipboard_incrementally(&mut self, payloads: &[(&str, &[u8])], chunk: usize) {
        self.chunk = Some(chunk.max(1));
        self.claim(payloads);
    }

    fn claim(&mut self, payloads: &[(&str, &[u8])]) {
        self.offers = self.intern_offers(payloads);
        self.set_owner("CLIPBOARD", self.window);
    }

    /// Gives up the selection, so nobody owns it.
    pub fn release_clipboard(&mut self) {
        self.offers.clear();
        self.outgoing.clear();
        self.set_owner("CLIPBOARD", ffi::value::NONE);
    }

    /// Starts reading whatever owns the clipboard, in `target`.
    ///
    /// Asynchronous, like the real thing: [`service`](Self::service) drives it
    /// and [`take_read`](Self::take_read) collects the answer.
    pub fn read_clipboard(&mut self, target: &str) {
        let clipboard = self.atom("CLIPBOARD");
        let target = self.atom(target);
        let property = self.atom("PEER_SELECTION");
        self.incoming = Incoming {
            active: true,
            ..Incoming::default()
        };
        // SAFETY: the connection, window and atoms are live.
        unsafe {
            (self.lib.delete_property)(self.connection, self.window, property);
            (self.lib.convert_selection)(
                self.connection,
                self.window,
                clipboard,
                target,
                property,
                ffi::value::CURRENT_TIME,
            );
        }
        self.flush();
    }

    /// Starts one `MULTIPLE` conversion of every `(target, property)` pair.
    ///
    /// ICCCM's batch form, from the requestor's side: the pairs go on this
    /// peer's own window as an `ATOM_PAIR` list, the request names that
    /// property, and the owner writes each conversion into the property its
    /// pair names. [`take_read`](Self::take_read) then yields the list *as the
    /// owner left it* — a pair whose property atom came back `0` is one the
    /// owner refused — and [`own_property`](Self::own_property) reads each
    /// conversion out.
    pub fn read_clipboard_multiple(&mut self, pairs: &[(&str, &str)]) {
        let clipboard = self.atom("CLIPBOARD");
        let multiple = self.atom("MULTIPLE");
        let atom_pair = self.atom("ATOM_PAIR");
        let list = self.atom("PEER_MULTIPLE");
        let words: Vec<u32> = pairs
            .iter()
            .flat_map(|(target, property)| [self.atom(target), self.atom(property)])
            .collect();
        let bytes: Vec<u8> = words.iter().flat_map(|word| word.to_ne_bytes()).collect();
        // Every property the owner will write into is cleared first, so a value
        // read back afterwards cannot be one this peer left there itself.
        for (_, property) in pairs {
            let property = self.atom(property);
            self.delete_property(property);
        }
        self.set_property(self.window, list, atom_pair, 32, &bytes);
        self.incoming = Incoming {
            active: true,
            ..Incoming::default()
        };
        // SAFETY: the connection, window and atoms are live.
        unsafe {
            (self.lib.convert_selection)(
                self.connection,
                self.window,
                clipboard,
                multiple,
                list,
                ffi::value::CURRENT_TIME,
            );
        }
        self.flush();
    }

    /// Starts pulling the `INCR` transfer the owner left in property `name`.
    ///
    /// The counterpart to
    /// [`read_clipboard_multiple`](Self::read_clipboard_multiple) for a batch
    /// whose conversions were each too large for one `ChangeProperty`: the
    /// property holds an `INCR` header rather than the data, and the transfer
    /// only advances once the requestor deletes it. Several may run at once —
    /// which is the whole reason these are keyed by property while
    /// [`read_clipboard`](Self::read_clipboard) tracks a single outstanding
    /// read.
    ///
    /// The header is deleted rather than read: its value is a size estimate and
    /// appending it would corrupt the payload.
    pub fn pull_incremental(&mut self, name: &str) {
        let property = self.atom(name);
        self.pulls.retain(|pull| pull.property != property);
        self.pulls.push(Pull {
            property,
            bytes: Vec::new(),
            done: false,
        });
        self.delete_property(property);
        self.flush();
    }

    /// The bytes of a [`pull_incremental`](Self::pull_incremental) that has
    /// reached its zero-length terminator.
    ///
    /// `None` while the transfer is still running, so a test polls this the way
    /// it polls [`take_read`](Self::take_read).
    #[must_use]
    pub fn take_pull(&mut self, name: &str) -> Option<Vec<u8>> {
        let property = self.atom(name);
        let index = self
            .pulls
            .iter()
            .position(|pull| pull.property == property && pull.done)?;
        Some(self.pulls.remove(index).bytes)
    }

    /// A property on this peer's own window, by name, as raw bytes.
    ///
    /// `None` for a property that is not there — which, after a `MULTIPLE`, is
    /// what a target the owner refused looks like.
    #[must_use]
    pub fn own_property(&mut self, name: &str) -> Option<Vec<u8>> {
        let property = self.atom(name);
        self.read_property(property).map(|(_, bytes)| bytes)
    }

    /// Whether the outstanding read has been answered, without taking it.
    #[must_use]
    pub fn has_answer(&self) -> bool {
        self.incoming.done.is_some()
    }

    /// The answer to a [`read_clipboard`](Self::read_clipboard), once it
    /// arrives.
    ///
    /// `None` while it is still outstanding; `Some(None)` when the owner
    /// refused.
    #[must_use]
    pub fn take_read(&mut self) -> Option<Option<Vec<u8>>> {
        self.incoming.done.take()
    }

    pub(super) fn answer_request(&mut self, raw: &[u8]) {
        let Some(event) = read_wire::<ffi::SelectionRequestEvent>(raw) else {
            return;
        };
        let targets_atom = self.atom("TARGETS");
        let incr_atom = self.atom("INCR");
        // Which selection is being converted decides which payload answers it.
        // Without this a drag and a clipboard offer held at the same time would
        // answer each other's conversions, and the suite could not tell a
        // backend that routes them correctly from one that does not.
        let xdnd_selection = self.atom("XdndSelection");
        let offers = if event.selection == xdnd_selection {
            self.xdnd_conversions += 1;
            if let Some(drag) = self.drag.as_mut() {
                drag.converted_at = Some(event.time);
            }
            core::mem::take(&mut self.xdnd_offers)
        } else {
            core::mem::take(&mut self.offers)
        };
        self.answer_from(&event, &offers, targets_atom, incr_atom);
        if event.selection == xdnd_selection {
            self.xdnd_offers = offers;
        } else {
            self.offers = offers;
        }
    }

    /// The body of [`answer_request`](Self::answer_request), against one
    /// selection's offers.
    fn answer_from(
        &mut self,
        event: &ffi::SelectionRequestEvent,
        offers: &[Offer],
        targets_atom: u32,
        incr_atom: u32,
    ) {
        let property = if event.property == 0 {
            event.target
        } else {
            event.property
        };
        let mut answered = 0;

        if event.target == targets_atom && !offers.is_empty() {
            let mut list = vec![targets_atom];
            list.extend(offers.iter().map(|offer| offer.target));
            self.set_property(
                event.requestor,
                property,
                ffi::value::ATOM_ATOM,
                32,
                &list
                    .iter()
                    .flat_map(|word| word.to_ne_bytes())
                    .collect::<Vec<u8>>(),
            );
            answered = property;
        } else if let Some(index) = offers.iter().position(|offer| offer.target == event.target) {
            let bytes = offers[index].bytes.clone();
            match self.chunk {
                Some(chunk) => {
                    let estimate = u32::try_from(bytes.len()).unwrap_or(u32::MAX);
                    self.set_property(
                        event.requestor,
                        property,
                        incr_atom,
                        32,
                        &estimate.to_ne_bytes(),
                    );
                    self.select_property_changes(event.requestor);
                    self.outgoing.push(Outgoing {
                        requestor: event.requestor,
                        property,
                        target: event.target,
                        bytes,
                        offset: 0,
                        chunk,
                        terminated: false,
                    });
                }
                None => {
                    self.set_property(event.requestor, property, event.target, 8, &bytes);
                }
            }
            answered = property;
        }

        let notify = ffi::SelectionNotifyEvent {
            response_type: ffi::event::SELECTION_NOTIFY,
            pad0: 0,
            sequence: 0,
            time: event.time,
            requestor: event.requestor,
            selection: event.selection,
            target: event.target,
            property: answered,
            pad1: [0; 8],
        };
        // SAFETY: the connection and requestor are live, and `SendEvent` reads
        // exactly the 32 bytes a `SelectionNotifyEvent` is.
        unsafe {
            (self.lib.send_event)(
                self.connection,
                0,
                event.requestor,
                0,
                ptr::from_ref(&notify).cast::<c_char>(),
            );
        }
        self.flush();
    }

    pub(super) fn collect_notify(&mut self, raw: &[u8]) {
        let Some(event) = read_wire::<ffi::SelectionNotifyEvent>(raw) else {
            return;
        };
        if !self.incoming.active {
            return;
        }
        if event.property == 0 {
            self.incoming.active = false;
            self.incoming.done = Some(None);
            return;
        }
        let incr = self.atom("INCR");
        let Some((type_, bytes)) = self.read_property(event.property) else {
            self.incoming.active = false;
            self.incoming.done = Some(None);
            return;
        };
        if type_ == incr {
            self.incoming.incremental = true;
            self.delete_property(event.property);
            self.flush();
            return;
        }
        self.incoming.active = false;
        self.incoming.done = Some(Some(bytes));
    }

    pub(super) fn property(&mut self, raw: &[u8]) {
        /// `XCB_PROPERTY_NEW_VALUE`.
        const NEW_VALUE: u8 = 0;
        /// `XCB_PROPERTY_DELETE`.
        const DELETED: u8 = 1;
        let Some(event) = read_wire::<ffi::PropertyNotifyEvent>(raw) else {
            return;
        };
        self.last_time = event.time;
        self.property_notifies = self.property_notifies.wrapping_add(1);

        // A `MULTIPLE` starts one transfer per pair, so these are matched on
        // the property the chunk arrived in rather than on there being a single
        // outstanding read. Checked first for the same reason: the branch below
        // does not look at the property at all.
        if event.state == NEW_VALUE
            && let Some(index) = self
                .pulls
                .iter()
                .position(|pull| pull.property == event.atom && !pull.done)
        {
            let bytes = self
                .read_property(event.atom)
                .map_or_else(Vec::new, |(_, bytes)| bytes);
            self.delete_property(event.atom);
            self.flush();
            if bytes.is_empty() {
                self.pulls[index].done = true;
            } else {
                self.pulls[index].bytes.extend_from_slice(&bytes);
            }
            return;
        }

        if event.state == NEW_VALUE && self.incoming.active && self.incoming.incremental {
            let bytes = self
                .read_property(event.atom)
                .map_or_else(Vec::new, |(_, bytes)| bytes);
            self.delete_property(event.atom);
            self.flush();
            if bytes.is_empty() {
                self.incoming.active = false;
                self.incoming.done = Some(Some(core::mem::take(&mut self.incoming.bytes)));
            } else {
                self.incoming.bytes.extend_from_slice(&bytes);
            }
            return;
        }

        if event.state == DELETED
            && let Some(index) = self
                .outgoing
                .iter()
                .position(|out| out.requestor == event.window && out.property == event.atom)
        {
            self.push_chunk(index);
        }
    }

    fn push_chunk(&mut self, index: usize) {
        let (requestor, property, target, chunk, finished) = {
            let out = &mut self.outgoing[index];
            if out.terminated {
                (out.requestor, out.property, out.target, Vec::new(), true)
            } else if out.offset >= out.bytes.len() {
                out.terminated = true;
                (out.requestor, out.property, out.target, Vec::new(), true)
            } else {
                let end = out.bytes.len().min(out.offset + out.chunk);
                let piece = out.bytes[out.offset..end].to_vec();
                out.offset = end;
                (out.requestor, out.property, out.target, piece, false)
            }
        };
        self.set_property(requestor, property, target, 8, &chunk);
        self.flush();
        if finished {
            self.outgoing.remove(index);
        }
    }

    fn delete_property(&self, property: u32) {
        // SAFETY: the connection and window are live.
        unsafe { (self.lib.delete_property)(self.connection, self.window, property) };
    }

    fn select_property_changes(&self, xid: u32) {
        let values = [ffi::event_mask::PROPERTY_CHANGE];
        // SAFETY: the connection is live and the value list has exactly the one
        // word the `EVENT_MASK` bit declares.
        unsafe {
            (self.lib.change_window_attributes)(
                self.connection,
                xid,
                ffi::cw::EVENT_MASK,
                values.as_ptr().cast::<c_void>(),
            );
        }
    }

    /// Reads a property on the peer's own window, in full.
    fn read_property(&self, property: u32) -> Option<(u32, Vec<u8>)> {
        self.property_on(self.window, property)
    }
}
