//! Authoritative server: fixed-tick simulation loop and snapshot emission.
//!
//! The server is the single source of truth. Each tick it drains client inputs
//! into a jitter buffer that holds each until the tick it targets
//! (`input_buffer`), advances the ECS world, and broadcasts a per-system
//! snapshot over an unreliable transport channel. Snapshots are delta-encoded against the
//! client's last-acked baseline (P2b protocol) and carry a per-session MAC
//! (see [`crcbl_net::auth`]) — an unauthenticated packet reaches nothing but
//! the error counter.

pub mod bans;
pub mod cadence;
pub mod host;
mod input_buffer;
mod peer;
pub mod sim_hash;

pub use bans::{Denylist, DenylistError, MAX_BAN_REASON_CHARS};
pub use host::{
    AppliedSimSet, EventNotSent, FramesFault, Host, HostConfig, HostModule, PeerEvent, PeerFrames,
    PeerId, PeerInputs, ResimError, RosterChange, RosterFault, SCENE_FETCH_BYTES_PER_SECOND,
    TickInputs,
};
pub use peer::{PeerStats, SnapshotTooLarge, UpdateTooLarge};

pub use crcbl_net::rate_limit;
// Moved to `crcbl-net`, where the client can reach it too; kept here so
// existing callers do not churn.
pub use crcbl_net::rate_limit::InboundRateLimitConfig;
pub use crcbl_net::replicated_system_id;
// Moved to `crcbl-net`, where a replay's reader holds recorded frames to it
// too; kept here so existing callers do not churn.
pub use crcbl_net::MAX_CLIENT_INPUTS_PER_TICK;

use std::fmt;
use std::time::Duration;

use crcbl_core::{FrameClock, PlayerId, TickId};
use crcbl_ecs::{ClientInputs, GameModule, World};
use crcbl_net::reliable::EndpointStats;
use crcbl_net::{
    HandshakeGate, HandshakeResult, ProtocolCompatibility, SectorId, SessionConfig, SessionId,
    SessionState, Transport,
};

use peer::{Counters, PeerSession};

/// Snapshots the server will keep delta-encoding against the same acked
/// baseline before it gives up and sends a keyframe.
///
/// A client whose acks stop making progress — because the delta it needs was
/// lost, or because its baseline was evicted from the ring — cannot recover on
/// its own: it will reject every delta that targets a baseline it does not
/// have, forever. This bounds that stall, and is the server half of the same
/// guarantee the client makes by re-announcing its baseline.
///
/// Counted in snapshots rather than ticks because a session the rate drop
/// ([`cadence`]) has slowed is sent, and acknowledges, fewer of them: in
/// ticks, it would be given only a fraction as many snapshots to make
/// progress before its client was reset with a keyframe.
const KEYFRAME_RECOVERY_SNAPSHOTS: u32 = 32;

/// The refusal a [`Server`] answers every console set with.
const SERVER_TAKES_NO_SIM_SETS: &str =
    "this server keeps no simulation variables; a `Host` applies console sets";

// ---------------------------------------------------------------------------
// Server
// ---------------------------------------------------------------------------

/// The authoritative server: owns the ECS [`World`], drives the fixed-tick
/// simulation loop, and emits per-tick delta-encoded snapshots over the
/// [`Transport`].
pub struct Server<T: Transport> {
    world: World,
    transport: T,
    clock: FrameClock,
    /// The one client's session, credential, channel, budgets and inputs.
    peer: PeerSession,
    /// Who the hello that opened the current session said it is.
    player: Option<PlayerId>,
    session_config: SessionConfig,
    next_session_id: u64,
    session_terminated: bool,
    handshake_gate: HandshakeGate,
    rate_limit_config: InboundRateLimitConfig,
    now: Duration,
    counters: Counters,
    /// Optional game logic module (ticked after the ECS schedule).
    module: Option<Box<dyn GameModule>>,
}

impl<T: Transport> Server<T> {
    /// Create a server with explicit protocol compatibility identifiers.
    ///
    /// There is deliberately no constructor that defaults them:
    /// [`ProtocolCompatibility::DEFAULT`] carries zero engine and schema ids,
    /// which protect nothing, and a networked embedding must supply its own.
    ///
    /// The world's fixed timestep is set from `tick_hz`, so every system
    /// integrates at the rate the server actually runs.
    ///
    /// # Panics
    ///
    /// Panics if `tick_hz` is zero, or if either compatibility identifier is
    /// zero.
    ///
    /// # Errors
    ///
    /// Returns the entropy source's error — the OS CSPRNG failing on native, or
    /// an unseeded source on `wasm32` — rather than issuing a predictable resume
    /// credential.
    pub fn try_new_with_compatibility(
        mut world: World,
        transport: T,
        tick_hz: u32,
        compatibility: ProtocolCompatibility,
    ) -> Result<Self, crcbl_rand::Error> {
        compatibility.assert_explicit();
        let clock = FrameClock::new(tick_hz);
        world.set_tick_dt(clock.tick_dt_secs());
        let config = SessionConfig::default();
        let session_id = SessionId(1);
        let resume_token = peer::generate_resume_token()?;
        let rate_limit_config = InboundRateLimitConfig::for_tick_rate(tick_hz);
        let input_horizon_ticks = input_buffer::horizon_ticks(clock.tick_dt());
        Ok(Self {
            world,
            transport,
            clock,
            peer: PeerSession::new(
                session_id,
                &config,
                resume_token,
                rate_limit_config,
                Duration::ZERO,
                input_horizon_ticks,
            ),
            player: None,
            session_config: config,
            next_session_id: session_id.0 + 1,
            session_terminated: false,
            handshake_gate: HandshakeGate::new(compatibility),
            rate_limit_config,
            now: Duration::ZERO,
            counters: Counters::default(),
            module: None,
        })
    }

    /// Feed the current time from a [`crcbl_core::time::TimeSource`].
    ///
    /// Returns how many ticks ran this frame.
    pub fn update(&mut self, now: std::time::Duration) -> u32 {
        self.now = now;
        self.clock.update(now);
        let mut ticks = 0u32;
        while self.clock.consume_tick() {
            self.tick();
            ticks += 1;
        }
        ticks
    }

    /// Run one tick: consume inputs from transport (including acks), tick the
    /// world (ECS schedule), tick the game module (if any), sweep what the
    /// module destroyed, emit delta-encoded snapshot.
    fn tick(&mut self) {
        let was_connected = self.peer.session.state() == SessionState::Connected;
        self.peer.begin_tick();
        self.drain_inputs();
        self.peer.release_inputs(self.clock.tick());
        self.refuse_console_sets();
        self.refuse_edits();
        self.update_session_for_transport();
        self.world.tick();
        if let Some(ref mut module) = self.module {
            // Three disjoint field borrows: the module, the world it mutates,
            // and the inputs it reads. That is why the inputs are an argument
            // and not something the module reaches back through `Server` for.
            module.tick(
                &mut self.world,
                ClientInputs::new(&self.peer.client_inputs, self.peer.dropped_inputs)
                    .with_player(self.player),
            );
        }
        // `World::despawn` only marks: the entity stays in the pool and in
        // every system's storage until a sweep. `World::tick` sweeps at its own
        // end, which is *before* the module ran — so without this second sweep
        // the snapshot below serialises everything the module just destroyed
        // and the client is told about entities the server no longer has. The
        // queue is almost always empty here and `sweep` returns immediately
        // when it is.
        self.world.sweep();
        if was_connected
            && self.peer.session.state() == SessionState::Connected
            && self.peer.snapshot_due()
        {
            self.emit_snapshot();
        }
    }

    /// Answer every console set the peer sent with a refusal: a `Server`
    /// keeps no simulation variables — a [`Host`] does — and a client that
    /// asked is told so rather than left waiting.
    fn refuse_console_sets(&mut self) {
        for set in std::mem::take(&mut self.peer.console_sets) {
            let reply = crcbl_net::ConsoleReply {
                name: set.name,
                value: set.value,
                outcome: crcbl_net::ConsoleOutcome::Refused(SERVER_TAKES_NO_SIM_SETS.to_owned()),
            };
            self.peer
                .send_console_reply(&mut self.transport, &reply, &mut self.counters);
        }
    }

    /// Answer every edit and scene fetch the peer sent with a refusal: a
    /// `Server` serves no scene for editing — a [`Host`] told to does — and a
    /// client that asked is told so, by code, rather than left waiting.
    fn refuse_edits(&mut self) {
        for request in std::mem::take(&mut self.peer.edit_requests) {
            let reply = peer::not_serving_edits(&request);
            self.peer
                .send_edit_reply(&mut self.transport, &reply, &mut self.counters);
        }
        for fetch_id in std::mem::take(&mut self.peer.scene_fetches) {
            let reply = peer::not_serving_scene(fetch_id);
            self.peer
                .send_scene_refusal(&mut self.transport, &reply, &mut self.counters);
        }
    }

    fn update_session_for_transport(&mut self) {
        if !self.transport.is_connected() && self.peer.session.state() == SessionState::Connected {
            self.peer
                .session
                .on_disconnect(self.now, &self.session_config);
        }
        let was_reconnecting = self.peer.session.state() == SessionState::Reconnecting;
        self.peer.session.expire_if_timed_out(self.now);
        if was_reconnecting && self.peer.session.state() == SessionState::Disconnected {
            self.session_terminated = true;
        }
    }

    /// Consume queued client messages: handshake, inputs, and acks.
    ///
    /// Inputs are held for the tick each targets (`input_buffer`); the ones
    /// due now are released to this tick's [`GameModule::tick`] after.
    ///
    /// Each channel is drained under its own budget, so exhausting one leaves
    /// the other readable.
    fn drain_inputs(&mut self) {
        for reliable in [true, false] {
            loop {
                let received = if reliable {
                    self.transport.recv_reliable()
                } else {
                    self.transport.recv()
                };
                match received {
                    Ok(Some(msg)) => {
                        if !self.peer.charge_inbound_budget(
                            reliable,
                            msg.payload.len(),
                            self.now,
                            &mut self.counters,
                        ) {
                            break;
                        }
                        self.process_inbound_message(&msg.payload);
                    }
                    Ok(None) => break,
                    Err(crcbl_net::TransportError::Disconnected) => break,
                    Err(_) => {
                        self.counters.processing_errors += 1;
                        break;
                    }
                }
            }
        }
    }

    /// Dispatch one inbound payload on its tag byte.
    ///
    /// Only the handshake travels unauthenticated — it is what establishes the
    /// key. Everything else must carry a valid session MAC, so a spoofer who
    /// can read tick ids off the wire still cannot move this session's state.
    fn process_inbound_message(&mut self, payload: &[u8]) {
        match payload.first().copied() {
            Some(crcbl_net::codec::HELLO_TAG) => match crcbl_net::decode_hello(payload) {
                Ok(hello) => self.handle_hello(hello),
                Err(_) => self.counters.processing_errors += 1,
            },
            Some(crcbl_net::auth::AUTH_TAG) => self.peer.process_authenticated_message(
                payload,
                self.clock.tick(),
                &mut self.counters,
            ),
            _ => self.counters.processing_errors += 1,
        }
    }

    fn handle_hello(&mut self, hello: crcbl_net::Hello) {
        if self.session_terminated
            && self.peer.session.state() == SessionState::Disconnected
            && hello.session_token.is_none()
            && let Err(error) = self.rotate_session()
        {
            self.counters.processing_errors += 1;
            self.send_handshake_result(peer::entropy_failure(hello.generation, error));
            return;
        }
        let mut result = self.handshake_gate.validate(
            &hello,
            self.peer.session.session_id(),
            self.peer.resume_token,
            self.clock.tick(),
        );
        if matches!(result, HandshakeResult::Accept { .. }) {
            let expected_token = self.peer.resume_token;
            match self.peer.session.state() {
                SessionState::Disconnected => {
                    if hello.session_token.is_some() {
                        result = peer::invalid_session_token(
                            hello.generation,
                            "fresh handshake must not include a session token",
                        );
                    } else {
                        self.peer.session.begin_handshake();
                        self.peer
                            .session
                            .on_connected(hello.engine_build_id, hello.schema_hash);
                        self.peer.adopt_session_key();
                        self.player = Some(hello.player);
                    }
                }
                SessionState::Reconnecting => {
                    if !hello
                        .session_token
                        .is_some_and(|token| token == expected_token)
                    {
                        result = peer::invalid_session_token(
                            hello.generation,
                            "reconnect session token does not match",
                        );
                    } else {
                        match peer::generate_resume_token() {
                            Ok(resume_token) => {
                                if self.peer.session.can_reconnect(
                                    self.now,
                                    hello.engine_build_id,
                                    hello.schema_hash,
                                ) {
                                    if let HandshakeResult::Accept {
                                        resume_token: accepted_token,
                                        ..
                                    } = &mut result
                                    {
                                        *accepted_token = resume_token;
                                    }
                                    if self.send_handshake_result(result)
                                        && self.peer.session.try_reconnect(
                                            self.now,
                                            hello.engine_build_id,
                                            hello.schema_hash,
                                        )
                                    {
                                        // Rotating the token rotates the MAC
                                        // key, which restarts the replay
                                        // counter space for the new session.
                                        self.peer.resume_token = resume_token;
                                        self.peer.adopt_session_key();
                                    }
                                    return;
                                }
                                self.peer.session.expire_if_timed_out(self.now);
                                if self.peer.session.state() == SessionState::Disconnected {
                                    self.session_terminated = true;
                                }
                                result = peer::invalid_session_token(
                                    hello.generation,
                                    "reconnect grace period expired",
                                );
                            }
                            Err(error) => {
                                self.counters.processing_errors += 1;
                                result = peer::entropy_failure(hello.generation, error);
                            }
                        }
                    }
                }
                SessionState::Handshaking => {
                    result = peer::invalid_session_token(
                        hello.generation,
                        "handshake is already in progress",
                    );
                }
                // Its own token, or none: the link is the credential, and a
                // client that timed out its first hello says hello again
                // without one. The session's key starts over with the
                // client's, which adopts it afresh on every Accept.
                SessionState::Connected => match hello.session_token {
                    Some(token) if token != expected_token => {
                        result = peer::invalid_session_token(
                            hello.generation,
                            "session token does not match",
                        );
                    }
                    _ => self.peer.adopt_session_key(),
                },
            }
        }
        self.send_handshake_result(result);
    }

    fn rotate_session(&mut self) -> Result<(), crcbl_rand::Error> {
        let resume_token = peer::generate_resume_token()?;
        let session_id = SessionId(self.next_session_id);
        self.next_session_id = self.next_session_id.wrapping_add(1);
        self.peer
            .replace_session(session_id, &self.session_config, resume_token);
        self.session_terminated = false;
        Ok(())
    }

    fn send_handshake_result(&mut self, result: HandshakeResult) -> bool {
        peer::send_handshake_result(&mut self.transport, &result, &mut self.counters)
    }

    /// Build snapshots from the ECS schedule, delta-encode against the
    /// client's baseline, and send.
    fn emit_snapshot(&mut self) {
        let tick = self.clock.tick();
        let sector = SectorId::ZERO;
        let Some(current) = peer::current_baseline(&self.world, sector, tick, &mut self.counters)
        else {
            return;
        };
        self.peer.send_snapshot(
            &mut self.transport,
            sector,
            current,
            &self.world,
            &mut self.counters,
        );
    }

    /// Replace the transport after a disconnect. The next valid resume handshake
    /// within the configured grace period returns the session to `Connected`.
    pub fn reconnect(&mut self, transport: T) {
        self.transport = transport;
    }

    /// Reconnect grace configuration for deterministic tests and embeddings.
    pub fn set_session_config(&mut self, session_config: SessionConfig) {
        self.session_config = session_config;
    }

    /// Configure deterministic per-client inbound traffic limits.
    ///
    /// The budget applies to each delivery channel independently, and
    /// reconfiguration resets both buckets to one second of the new budget.
    pub fn set_inbound_rate_limit_config(&mut self, config: InboundRateLimitConfig) {
        self.rate_limit_config = config;
        self.peer.reconfigure_rate_limit(config, self.now);
    }

    /// Attach a [`GameModule`] to drive game-specific per-tick logic.
    ///
    /// The module's [`GameModule::tick`] is called every server tick after the
    /// ECS schedule runs, and is handed the [`ClientInputs`] held for that
    /// tick — which is the only way client input reaches game
    /// logic. Only one module can be attached at a time; calling this again
    /// replaces any existing module.
    ///
    /// Whatever the module despawns is swept before the tick's snapshot is
    /// serialised, so a destruction is replicated on the tick it happened.
    /// Within one call to [`GameModule::tick`] a despawned entity is still
    /// readable — the sweep runs once that call returns — but it is gone by the
    /// next tick, and no snapshot ever carries it.
    pub fn set_module(&mut self, module: Box<dyn GameModule>) {
        self.module = Some(module);
    }

    /// Number of messages dropped because their message-rate budget was exhausted.
    #[must_use]
    pub fn rate_limited_message_count(&self) -> u64 {
        self.counters.rate_limited_messages
    }

    /// Number of messages dropped because their byte-rate budget was exhausted.
    #[must_use]
    pub fn rate_limited_byte_count(&self) -> u64 {
        self.counters.rate_limited_bytes
    }

    /// Number of input frames refused because the tick they target was
    /// already holding [`MAX_CLIENT_INPUTS_PER_TICK`].
    ///
    /// A growing value means a peer is sending input faster than this server
    /// will hold it. The frames were never stored and are not recoverable;
    /// this is what keeps their loss from being silent.
    #[must_use]
    pub fn dropped_input_count(&self) -> u64 {
        self.counters.dropped_inputs
    }

    /// Number of input frames that arrived after the tick they target had
    /// run, and were applied on the next tick instead.
    ///
    /// A growing value means the client's input lead falls short of its
    /// link: its inputs land a tick or more after the moment they describe.
    #[must_use]
    pub fn late_input_count(&self) -> u64 {
        self.counters.late_inputs
    }

    /// Number of input frames refused for targeting a tick further ahead
    /// than [`crcbl_net::MAX_INPUT_LEAD`] — more than this server holds.
    #[must_use]
    pub fn early_input_count(&self) -> u64 {
        self.counters.early_inputs
    }

    /// Number of messages rejected because they were unauthenticated, carried
    /// a bad MAC, or replayed a counter.
    ///
    /// A non-zero and growing value on a healthy link means someone is
    /// injecting packets.
    #[must_use]
    pub fn auth_failure_count(&self) -> u64 {
        self.counters.auth_failures
    }

    /// Who the client said it is in the hello that opened its current
    /// session, or `None` before a client has connected.
    #[must_use]
    pub const fn player(&self) -> Option<PlayerId> {
        self.player
    }

    /// Current session lifecycle state.
    #[must_use]
    pub fn session_state(&self) -> SessionState {
        self.peer.session.state()
    }

    /// What the client's session reports about the snapshots it is sent: its
    /// current snapshot interval and the updates withheld as too long.
    #[must_use]
    pub fn peer_stats(&self) -> PeerStats {
        self.peer.stats()
    }

    /// What the client's transport measures of its link — round trip,
    /// jitter, loss, resends and bytes ([`Transport::link_stats`]) — or
    /// `None` when the transport measures nothing, as an in-memory one does
    /// not, or has no link to measure. [`Host::peer_link_stats`] for the one
    /// peer this server holds.
    #[must_use]
    pub fn peer_link_stats(&self) -> Option<EndpointStats> {
        self.transport.link_stats()
    }

    /// Number of unrecoverable transport, encoding, decoding, or lifecycle errors.
    #[must_use]
    pub fn processing_error_count(&self) -> u64 {
        self.counters.processing_errors
    }

    /// Whether the transport is still connected.
    #[must_use]
    pub fn is_connected(&self) -> bool {
        self.transport.is_connected()
    }

    /// Borrow the world (for inspection).
    #[must_use]
    pub fn world(&self) -> &World {
        &self.world
    }

    /// Mutably borrow the world.
    #[must_use]
    pub fn world_mut(&mut self) -> &mut World {
        &mut self.world
    }

    /// The current tick id.
    #[must_use]
    pub fn tick_id(&self) -> TickId {
        self.clock.tick()
    }
}

impl<T: Transport> fmt::Debug for Server<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Server")
            .field("world", &self.world)
            .field("clock", &self.clock)
            .field("connected", &self.transport.is_connected())
            .field("session_state", &self.peer.session.state())
            .finish()
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests;
