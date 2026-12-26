//! Rendering client: delta-apply, interpolation buffer, input send.
//!
//! The client sends its input to the server each tick, stamped with a tick
//! running ahead of the server's by its input lead (see [`input_lead`]), and
//! buffers incoming delta-encoded snapshots. Each delta is applied to a local [`Baseline`]
//! to reconstruct the full server state, and the state it reconstructs is
//! buffered by server tick. Playback runs an adaptive playout delay behind
//! the newest snapshot (see [`playout`]) and interpolates between the two
//! buffered snapshots either side of it for smooth rendering.
//!
//! Every message except the handshake itself carries a per-session MAC (see
//! [`crcbl_net::auth`]); a snapshot that does not verify never reaches the
//! baseline.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt;
use std::time::Duration;

use crcbl_core::{FrameClock, PlayerId, TickId};
use crcbl_ecs::World;
use crcbl_net::auth::SessionCrypto;
use crcbl_net::rate_limit::{InboundRateLimitConfig, InboundRateLimiter};
use crcbl_net::{
    AuthError, Baseline, ConsoleReply, ConsoleSet, ConsoleTextTooLong, DeltaCodec, EditGesture,
    EditNotice, EditReply, EditRequest, EditTooLong, HandshakeResult, Hello, Message, MessageKind,
    ProtocolCompatibility, RejectReason, ResumeToken, SceneAssembly, SectorId, SessionEndReason,
    SessionId, Transport, TransportError, Trust, replicated_system_id,
};
use crcbl_phys::{PhysicsSystem, Transform};

mod handshake;
pub mod input_lead;
mod interpolation;
pub mod playout;
pub mod query_world;
mod recv;
mod scene_fetch;
mod send;

#[cfg(test)]
use handshake::{HANDSHAKE_RETRY_BASE, HANDSHAKE_TIMEOUT, SESSION_PROOF_TIMEOUT};
use input_lead::InputLead;
pub use input_lead::InputLeadStats;
pub use interpolation::InterpolatedState;
use interpolation::{Frame, frame_from_baseline};
use playout::Playout;
pub use playout::PlayoutStats;
pub use query_world::ClientQueryWorld;
pub use scene_fetch::{SceneFetch, SceneFetchFailed};
pub use send::{ConsoleSetNotSent, EditNotSent};

/// The most server events held for the game to read. A game reads them every
/// frame, so the bound is only reached by one that never does — or by a
/// server sending far more than any game asks of it — and what arrives past it
/// is dropped and counted rather than held without limit.
pub const MAX_QUEUED_EVENTS: usize = 64;

/// How a client's session ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ended {
    /// The server said so, sealed with the session's key, before it closed
    /// the link.
    ByServer(SessionEndReason),
    /// The transport disconnected without a word from the server: the link
    /// died, or the server did.
    Lost,
}

/// Hold `item` at the back of `queue`, or refuse it once [`MAX_QUEUED_EVENTS`]
/// are waiting, returning whether it was held. The newest is the one refused,
/// for the reason the server refuses the newest input frame past its cap: the
/// ones held are what the game is about to read, in the order sent.
fn hold<T>(queue: &mut Vec<T>, item: T) -> bool {
    if queue.len() >= MAX_QUEUED_EVENTS {
        return false;
    }
    queue.push(item);
    true
}

// ---------------------------------------------------------------------------
// Client
// ---------------------------------------------------------------------------

/// The rendering client: sends input to the server, applies incoming
/// delta-encoded snapshots, and provides interpolated entity state for smooth
/// frame-rate rendering.
pub struct Client<T: Transport> {
    /// Local ECS world (receives snapshots).
    world: World,
    /// Transport to the server.
    transport: T,
    /// Client-side frame clock for the render alpha before two snapshots are
    /// buffered.
    clock: FrameClock,
    /// The input clock: which server tick each input is stamped with.
    input_lead: InputLead,
    /// The ticks the input clock reached this update, kept between updates
    /// so its buffer is reused.
    due_input_ticks: Vec<TickId>,
    /// Sectors this client currently accepts replication for.
    subscribed_sectors: HashSet<SectorId>,
    /// Buffered frames after delta apply, oldest first, keyed by sector: from
    /// the one at or just behind playback to the newest, at most
    /// `frame_capacity`.
    frames: HashMap<SectorId, VecDeque<Frame>>,
    /// The most frames a sector's buffer holds at this client's tick rate:
    /// see [`playout::jitter_buffer_capacity`].
    frame_capacity: usize,
    /// Input data to send on the next tick.
    pending_input: Vec<u8>,
    /// Accumulated baselines for delta application, keyed by sector.
    baselines: HashMap<SectorId, Baseline>,
    /// The playout delay and the playback position it steers.
    playout: Playout,
    now: Duration,
    session_id: Option<SessionId>,
    resume_token: Option<ResumeToken>,
    /// Authenticated channel; `None` until an [`HandshakeResult::Accept`]
    /// hands over a resume token to key it with.
    session_crypto: Option<SessionCrypto>,
    compatibility: ProtocolCompatibility,
    /// Who this client says it is in every hello.
    player: PlayerId,
    handshake_generation: u64,
    outstanding_handshake_generation: Option<u64>,
    /// When the outstanding hello was sent: its `Accept`'s arrival less this
    /// is the handshake's round trip, which the input lead starts from.
    hello_sent_at: Option<Duration>,
    /// When the outstanding hello stops being worth waiting for.
    handshake_deadline: Option<Duration>,
    /// Earliest time the next hello may be sent, after a retryable rejection.
    handshake_retry_at: Option<Duration>,
    handshake_attempts: u32,
    /// Consecutive `INVALID_SESSION_TOKEN` rejections while holding a resume
    /// token; reaching two drops the stale credential so the client falls back
    /// to a fresh join.
    handshake_token_rejections: u32,
    handshake_complete: bool,
    /// When an accepted session stops being given the benefit of the doubt,
    /// because nothing it received has opened. Cleared by the first message
    /// that does.
    session_proof_deadline: Option<Duration>,
    /// Consecutive accepted sessions whose key opened nothing; reaching two
    /// drops the resume token, on the same reasoning as
    /// `handshake_token_rejections`.
    unproven_sessions: u32,
    /// Set only by a rejection this build can never satisfy, and holding it.
    handshake_refusal: Option<RejectReason>,
    /// Why the server ended this session, once it has said so; cleared by
    /// [`Client::reconnect`].
    session_ended: Option<SessionEndReason>,
    /// The server's events not yet taken by [`Client::events`], oldest first,
    /// at most [`MAX_QUEUED_EVENTS`].
    events: Vec<Vec<u8>>,
    dropped_event_count: u64,
    /// The server's answers to this client's console sets not yet taken by
    /// [`Client::console_replies`], oldest first, at most
    /// [`MAX_QUEUED_EVENTS`]; what arrives past that is counted in
    /// [`Client::dropped_event_count`].
    console_replies: Vec<ConsoleReply>,
    /// The id the next [`Client::send_edit`] numbers its request with.
    next_edit_request: u64,
    /// The server's answers to this client's edits not yet taken by
    /// [`Client::edit_replies`], oldest first, at most [`MAX_QUEUED_EVENTS`];
    /// what arrives past that is counted in [`Client::dropped_event_count`].
    edit_replies: Vec<EditReply>,
    /// The edits the server applied, anyone's, not yet taken by
    /// [`Client::edit_notices`], oldest first, held as the replies are.
    edit_notices: Vec<EditNotice>,
    /// The id the next [`Client::fetch_scene`] numbers its fetch with.
    next_scene_fetch: u64,
    /// The parts of the one fetch in flight, joined as they arrive.
    scene_assembly: Option<SceneAssembly>,
    /// The fetches finished and not yet taken by [`Client::scene_fetches`],
    /// oldest first, held as the replies are.
    scene_fetches: Vec<SceneFetch>,
    reliable_rate_limiter: InboundRateLimiter,
    unreliable_rate_limiter: InboundRateLimiter,
    processing_error_count: u64,
    auth_failure_count: u64,
    rate_limited_message_count: u64,
    rate_limited_byte_count: u64,
    /// The sealed length of the last snapshot that opened.
    last_snapshot_bytes: usize,
}

impl<T: Transport> Client<T> {
    /// Create a client with explicit protocol compatibility identifiers,
    /// presenting itself as `player` in every hello.
    ///
    /// There is deliberately no constructor that defaults them:
    /// [`ProtocolCompatibility::DEFAULT`] carries zero engine and schema ids,
    /// which protect nothing. Nor the player: a default every client shared
    /// would be one player to the server's denylist and its duplicate rule.
    /// A game presents the id it keeps (`crcbl_store::identity`); a test or
    /// an in-process session, [`PlayerId::from_seed`].
    ///
    /// # Panics
    ///
    /// Panics if `tick_hz` is zero, or if either compatibility identifier is
    /// zero.
    #[must_use]
    pub fn new_with_compatibility(
        world: World,
        transport: T,
        tick_hz: u32,
        compatibility: ProtocolCompatibility,
        player: PlayerId,
    ) -> Self {
        compatibility.assert_explicit();
        let clock = FrameClock::new(tick_hz);
        let tick_rate_hz = 1.0 / clock.tick_dt_secs();
        let rate_limit_config = InboundRateLimitConfig::for_tick_rate(tick_hz);
        Self {
            world,
            transport,
            clock,
            input_lead: InputLead::new(tick_rate_hz),
            due_input_ticks: Vec::new(),
            subscribed_sectors: HashSet::from([SectorId::ZERO]),
            frames: HashMap::new(),
            frame_capacity: playout::jitter_buffer_capacity(tick_hz),
            pending_input: Vec::new(),
            baselines: HashMap::new(),
            playout: Playout::new(tick_rate_hz),
            now: Duration::ZERO,
            session_id: None,
            resume_token: None,
            session_crypto: None,
            compatibility,
            player,
            handshake_generation: 0,
            outstanding_handshake_generation: None,
            hello_sent_at: None,
            handshake_deadline: None,
            handshake_retry_at: None,
            handshake_attempts: 0,
            handshake_token_rejections: 0,
            handshake_complete: false,
            session_proof_deadline: None,
            unproven_sessions: 0,
            handshake_refusal: None,
            session_ended: None,
            events: Vec::new(),
            dropped_event_count: 0,
            console_replies: Vec::new(),
            next_edit_request: 1,
            edit_replies: Vec::new(),
            edit_notices: Vec::new(),
            next_scene_fetch: 1,
            scene_assembly: None,
            scene_fetches: Vec::new(),
            reliable_rate_limiter: InboundRateLimiter::new(rate_limit_config, Duration::ZERO),
            unreliable_rate_limiter: InboundRateLimiter::new(rate_limit_config, Duration::ZERO),
            processing_error_count: 0,
            auth_failure_count: 0,
            rate_limited_message_count: 0,
            rate_limited_byte_count: 0,
            last_snapshot_bytes: 0,
        }
    }

    /// Feed the current time.
    ///
    /// Drains received snapshots into the buffer, sends pending input for
    /// each tick the input clock reached ([`input_lead`]), moves playback on,
    /// and returns the interpolation alpha in `[0, 1]`.
    ///
    /// Playback trails the estimated latest server time by the playout delay
    /// ([`playout`]), so the alpha spans the two buffered snapshots either
    /// side of the playback position — not the newest two — measured in
    /// their *server* ticks, so it stays correct when a snapshot is lost or
    /// when the server sends one only every few ticks. With fewer than two
    /// snapshots buffered it falls back to the local frame clock's fraction.
    pub fn update(&mut self, now: std::time::Duration) -> f32 {
        self.now = now;
        self.clock.update(now);
        self.drive_handshake();
        // The frame clock only paces the fallback alpha now; the input clock
        // is the one inputs are stamped by.
        while self.clock.consume_tick() {}
        let mut due = std::mem::take(&mut self.due_input_ticks);
        self.input_lead
            .advance(now, self.playout.server_offset(), &mut due);
        for tick in due.drain(..) {
            if self.send_input(tick).is_err() {
                self.processing_error_count += 1;
            }
        }
        self.due_input_ticks = due;
        if self.recv_snapshots().is_err() {
            self.processing_error_count += 1;
        }
        self.playout.advance(now);
        self.drop_frames_behind_playback();
        self.interpolation_alpha()
    }

    /// Replace the accepted replication sector set.
    ///
    /// State for sectors omitted from the new set is dropped immediately.
    /// The default zero sector remains accepted only if included explicitly.
    pub fn set_subscribed_sectors(&mut self, sectors: impl IntoIterator<Item = SectorId>) {
        self.subscribed_sectors = sectors.into_iter().collect();
        self.baselines
            .retain(|sector, _| self.subscribed_sectors.contains(sector));
        self.frames
            .retain(|sector, _| self.subscribed_sectors.contains(sector));
    }

    /// Configure the inbound traffic budget.
    ///
    /// Applies to each delivery channel independently. Every accepted snapshot
    /// costs a baseline mutation and a reconstruction pass, so an unbounded
    /// drain lets whoever is sending decide how much work this client does.
    pub fn set_inbound_rate_limit_config(&mut self, config: InboundRateLimitConfig) {
        self.reliable_rate_limiter.reconfigure(config, self.now);
        self.unreliable_rate_limiter.reconfigure(config, self.now);
    }

    /// Set the input data for the next tick.
    ///
    /// The data is sent (unreliably, and authenticated once the session is
    /// established) to the server on each consumed tick until replaced by
    /// another `set_input` call.
    pub fn set_input(&mut self, input: Vec<u8>) {
        self.pending_input = input;
    }

    /// The tick id of the most recently applied delta-encoded snapshot in the
    /// default sector.
    #[must_use]
    pub fn last_applied_tick(&self) -> TickId {
        self.last_applied_tick_in(SectorId::ZERO)
    }

    /// The tick id of the most recently applied delta-encoded snapshot in `sector`.
    #[must_use]
    pub fn last_applied_tick_in(&self, sector: SectorId) -> TickId {
        self.baselines
            .get(&sector)
            .map_or(TickId::ZERO, |baseline| baseline.tick)
    }

    /// Number of entities in the client's reconstructed baseline in the default
    /// sector.
    #[must_use]
    pub fn baseline_entity_count(&self) -> usize {
        self.baseline_entity_count_in(SectorId::ZERO)
    }

    /// Number of entities in the client's reconstructed baseline in `sector`.
    #[must_use]
    pub fn baseline_entity_count_in(&self, sector: SectorId) -> usize {
        self.baselines
            .get(&sector)
            .map_or(0, Baseline::entity_count)
    }

    /// Number of systems in the client's reconstructed baseline in the default
    /// sector.
    #[must_use]
    pub fn baseline_system_count(&self) -> usize {
        self.baseline_system_count_in(SectorId::ZERO)
    }

    /// Number of systems in the client's reconstructed baseline in `sector`.
    #[must_use]
    pub fn baseline_system_count_in(&self, sector: SectorId) -> usize {
        self.baselines
            .get(&sector)
            .map_or(0, Baseline::system_count)
    }

    /// Process-local hash of the reconstructed baseline in `sector`.
    #[must_use]
    pub fn baseline_state_hash_in(&self, sector: SectorId) -> Option<u64> {
        self.baselines.get(&sector).map(Baseline::state_hash)
    }

    /// Every entity the server's system named `system` replicated, as its
    /// entity bits and the component bytes that system's
    /// [`replicate`](crcbl_ecs::SystemTrait::replicate) wrote, read from the
    /// default sector's reconstructed baseline in no particular order.
    ///
    /// How a game reads back state it replicates itself. Found by
    /// [`replicated_system_id`], as [`Client::interpolate`] finds the physics
    /// system's transforms, so another system's bytes never appear here.
    /// Empty before the first snapshot applies, and for a name the server
    /// does not replicate.
    pub fn replicated(&self, system: &str) -> impl Iterator<Item = (u64, &[u8])> {
        let wanted = replicated_system_id(system);
        self.baselines
            .get(&SectorId::ZERO)
            .into_iter()
            .flat_map(Baseline::iter_entities)
            .filter(move |&(system_id, _, _)| system_id == wanted)
            .map(|(_, entity_bits, data)| (entity_bits, data))
    }

    /// Who this client says it is in every hello.
    #[must_use]
    pub const fn player(&self) -> PlayerId {
        self.player
    }

    /// The accepted server session id, if the handshake has completed.
    #[must_use]
    pub fn session_id(&self) -> Option<SessionId> {
        self.session_id
    }

    /// Whether the client has given up handshaking with this server.
    ///
    /// True only after a rejection this build can never satisfy — a protocol,
    /// schema, or engine-build mismatch. Every other rejection is retried with
    /// backoff, because a client that latched on a transient one could be
    /// wedged by a single forged packet.
    #[must_use]
    pub fn handshake_blocked(&self) -> bool {
        self.handshake_refusal.is_some()
    }

    /// The rejection that made the client give up handshaking, while it has
    /// — see [`Client::handshake_blocked`]. Its code says which identifier
    /// disagreed and its message names both sides' values, which is what a
    /// player refused by a host needs to be told.
    #[must_use]
    pub fn handshake_refusal(&self) -> Option<&RejectReason> {
        self.handshake_refusal.as_ref()
    }

    /// How the session ended, or `None` while it has not.
    ///
    /// [`Ended::ByServer`] once the server's sealed session-end has arrived —
    /// the host left, kicked this client, or shut down — whether or not the
    /// transport has closed yet. [`Ended::Lost`] when the transport is
    /// disconnected and no such message came first.
    #[must_use]
    pub fn ended(&self) -> Option<Ended> {
        match self.session_ended {
            Some(reason) => Some(Ended::ByServer(reason)),
            None if !self.transport.is_connected() => Some(Ended::Lost),
            None => None,
        }
    }

    /// Take the events the server sent since the last call, oldest first —
    /// each the `data` of a `ServerToClient::Event`, which a server sends
    /// sealed on the reliable channel (`crcbl_server::Host::send_event`), so
    /// every one arrives once and in the order it was sent. What the bytes
    /// mean is the game's: this client only carries them, and a game must
    /// validate them as it would anything else off the wire.
    ///
    /// Held until taken, up to [`MAX_QUEUED_EVENTS`]; see
    /// [`Client::dropped_event_count`] for what arrived past that.
    pub fn events(&mut self) -> impl Iterator<Item = Vec<u8>> + '_ {
        self.events.drain(..)
    }

    /// Events, console replies, edit replies, edit notices and finished scene
    /// fetches dropped because [`MAX_QUEUED_EVENTS`] of their kind were
    /// already waiting to be taken.
    #[must_use]
    pub fn dropped_event_count(&self) -> u64 {
        self.dropped_event_count
    }

    /// Take the server's answers to this client's console sets since the last
    /// call, oldest first — each says whether the set applied, at which tick,
    /// or why it was refused, and prints as the line a console shows.
    pub fn console_replies(&mut self) -> impl Iterator<Item = ConsoleReply> + '_ {
        self.console_replies.drain(..)
    }

    /// Take the server's answers to this client's edits since the last call,
    /// oldest first — each names the request it answers and says whether it
    /// applied, at which revision, or why it was refused.
    pub fn edit_replies(&mut self) -> impl Iterator<Item = EditReply> + '_ {
        self.edit_replies.drain(..)
    }

    /// Take the edits the server applied since the last call, anyone's and
    /// this client's own, in the order it applied them — what a copy of the
    /// scene applies to stay the server's scene. A revision that is not one
    /// past the last one taken means a notice was dropped
    /// ([`Client::dropped_event_count`]) and the copy is stale.
    pub fn edit_notices(&mut self) -> impl Iterator<Item = EditNotice> + '_ {
        self.edit_notices.drain(..)
    }

    /// Number of unrecoverable transport, encoding, or decoding errors.
    #[must_use]
    pub fn processing_error_count(&self) -> u64 {
        self.processing_error_count
    }

    /// Number of messages rejected because they were unauthenticated, carried
    /// a bad MAC, or replayed a counter.
    #[must_use]
    pub fn auth_failure_count(&self) -> u64 {
        self.auth_failure_count
    }

    /// Number of inbound messages dropped by the message-rate budget.
    #[must_use]
    pub fn rate_limited_message_count(&self) -> u64 {
        self.rate_limited_message_count
    }

    /// Number of inbound messages dropped by the byte-rate budget.
    #[must_use]
    pub fn rate_limited_byte_count(&self) -> u64 {
        self.rate_limited_byte_count
    }

    /// The sealed length, in bytes, of the last snapshot that opened under
    /// the session key — applied or not — or zero before the first. The
    /// figure the host's `PeerStats::last_snapshot_bytes` reports for this
    /// client, read at this end; what the netgraph graphs on a joiner.
    #[must_use]
    pub fn last_snapshot_bytes(&self) -> usize {
        self.last_snapshot_bytes
    }

    /// Whether the transport is connected.
    #[must_use]
    pub fn is_connected(&self) -> bool {
        self.transport.is_connected()
    }

    /// The transport, for what only it can say: why a link ended, and its
    /// own counters.
    #[must_use]
    pub fn transport(&self) -> &T {
        &self.transport
    }

    /// Borrow the local world.
    #[must_use]
    pub fn world(&self) -> &World {
        &self.world
    }

    /// Mutably borrow the local world.
    #[must_use]
    pub fn world_mut(&mut self) -> &mut World {
        &mut self.world
    }

    // ------------------------------------------------------------------
    // Private helpers
    // ------------------------------------------------------------------

    /// Send pending input to the server for the given tick.
    fn send_input(&mut self, tick: TickId) -> Result<(), TransportError> {
        if self.pending_input.is_empty() {
            return Ok(());
        }
        let payload = crcbl_net::encode_client_to_server(&crcbl_net::ClientToServer::Input {
            tick,
            data: self.pending_input.clone(),
        });
        self.send_authenticated(payload)
    }

    /// Seal and send a payload on the unreliable channel.
    ///
    /// Before the handshake completes there is no key, and therefore nothing
    /// the server would accept — so the payload is dropped rather than sent in
    /// the clear.
    fn send_authenticated(&mut self, payload: Vec<u8>) -> Result<(), TransportError> {
        let Some(crypto) = self.session_crypto.as_mut() else {
            return Ok(());
        };
        let Ok(sealed) = crypto.seal(&payload) else {
            self.processing_error_count += 1;
            return Ok(());
        };
        self.transport.send_unreliable(Message::unreliable(sealed))
    }
}

impl<T: Transport> fmt::Debug for Client<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Client")
            .field("world", &self.world)
            .field("clock", &self.clock)
            .field("connected", &self.transport.is_connected())
            .field(
                "prev_snapshot_tick",
                &self
                    .playback_pair(SectorId::ZERO)
                    .map(|(prev, _)| prev.tick),
            )
            .field(
                "current_snapshot_tick",
                &self.playback_pair(SectorId::ZERO).map_or_else(
                    || {
                        self.frames
                            .get(&SectorId::ZERO)
                            .and_then(VecDeque::back)
                            .map(|frame| frame.tick)
                    },
                    |(_, current)| Some(current.tick),
                ),
            )
            .field(
                "buffered_snapshots",
                &self.frames.get(&SectorId::ZERO).map_or(0, VecDeque::len),
            )
            .field("playback_tick", &self.playout.playback_tick())
            .field("pending_input_len", &self.pending_input.len())
            .finish()
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod playout_tests;

#[cfg(test)]
mod tests;
