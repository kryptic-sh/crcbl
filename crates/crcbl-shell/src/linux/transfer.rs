//! The limits on a clipboard transfer, the same for both backends.
//!
//! Wayland moves a selection over a pipe and X11 through window properties,
//! but either way a peer chooses when bytes arrive, how many, and how often it
//! asks. One set of limits keeps the two backends from answering differently:
//! a UI that tuned its "pasting…" spinner against one must not need retuning
//! against the other.

use core::time::Duration;

/// How long a transfer may make no progress before it is abandoned.
///
/// The failure this bounds is a peer that takes the request and then never
/// writes (or never reads). Neither protocol has an event for it: a Wayland
/// transfer runs over a pipe the compositor only brokered, and an X11 peer that
/// stops answering just stops sending `PropertyNotify`.
///
/// It is an **idle** deadline: every byte that moves buys another timeout.
/// Applied to the transfer as a whole instead, it would abandon a paste that is
/// streaming perfectly well and merely happens to be large, reporting
/// [`Unavailable`](crate::ClipboardContent::Unavailable) for a clipboard that
/// was being delivered.
///
/// Two seconds: long enough that a large paste from a busy application is not
/// cut off, short enough that a paste which is never going to arrive answers
/// while the user is still looking at the menu they picked it from.
pub(crate) const TRANSFER_IDLE_TIMEOUT: Duration = Duration::from_secs(2);

/// The most a single read may accumulate, in bytes.
///
/// The *peer* decides how much it sends and this process has to hold it. 64 MiB
/// is far past any real clipboard payload and far short of a memory problem;
/// without a cap, another application chooses how much of this engine's address
/// space it uses.
pub(crate) const TRANSFER_MAX_BYTES: usize = 64 << 20;

/// The most outgoing transfers held at once.
///
/// Each holds a full copy of the offered bytes until the requestor has taken
/// them or [`TRANSFER_IDLE_TIMEOUT`] abandons it, and **the requestor decides
/// how many to start**: a Wayland peer by asking for the selection again, an X11
/// one also by listing one oversized target many times in a single `MULTIPLE`.
/// Answering faithfully multiplies this client's memory by a number another
/// process picked, and a real paste asks once per format.
/// [`TRANSFER_MAX_BYTES`] bounds each payload rather than their number.
///
/// The **newest** is refused rather than the oldest evicted: the transfers
/// already here are ones a peer is reading, and abandoning one of those would
/// truncate a paste that was arriving.
pub(crate) const PENDING_WRITES_CAPACITY: usize = 8;

/// The longest [`wait_events`](crate::Shell::wait_events) may sleep while a
/// transfer is in flight.
///
/// A peer that sends wakes the wait at once, since the pipes Wayland reads from
/// and the X socket are in the poll. Wayland's outgoing pipes are not: a
/// pending write is nearly always writable and would spin the loop, so this
/// interval is what feeds them. It is also how [`TRANSFER_IDLE_TIMEOUT`] is
/// reached, and not slept through, when nothing happens at all: without it an
/// editor idling with no timeout would never answer a stalled paste.
pub(crate) const TRANSFER_POLL_INTERVAL: Duration = Duration::from_millis(50);
