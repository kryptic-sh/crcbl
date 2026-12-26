//! The server's own tests: handshakes, inputs, snapshots and deltas,
//! replication, and the peer link.

use super::*;
use crcbl_ecs::Inspector;
use crcbl_ecs::System;
use crcbl_net::auth::SessionCrypto;
use crcbl_net::auth::{AUTH_OVERHEAD, AUTH_TAG};
use crcbl_net::{
    Baseline, DeltaCodec, InMemoryTransport, MAX_IN_MEMORY_MESSAGE_BYTES, Message, MessageKind,
    ResumeToken, Trust,
};

// ── Helpers ────────────────────────────────────────────────────────────

/// Explicit identifiers, as a networked embedding must supply. The default
/// protocol version is used deliberately, so the shipped constant is what
/// these tests exercise.
const COMPATIBILITY: ProtocolCompatibility = ProtocolCompatibility {
    protocol_version: ProtocolCompatibility::DEFAULT.protocol_version,
    engine_build_id: 0x0043_5243_424C,
    schema_hash: 0x0053_5256,
};

/// Who every hello these tests write says it is.
const HELLO_PLAYER: PlayerId = PlayerId::from_bytes([0x5E; PlayerId::BYTES]);

const TICK: Duration = Duration::from_nanos(16_666_667);

fn server<T: Transport>(world: World, transport: T) -> Server<T> {
    Server::try_new_with_compatibility(world, transport, 60, COMPATIBILITY)
        .expect("OS CSPRNG available")
}

/// Build a world with one system ("position") containing one entity.
fn world_with_one_entity() -> World {
    let mut world = World::new();
    let e = world.spawn();
    let mut sys = System::<f32>::new("position");
    sys.attach(e, 0.0);
    world.register_system(Box::new(sys));
    world
}

fn hello(generation: u64, session_token: Option<ResumeToken>) -> Vec<u8> {
    crcbl_net::encode_hello(&crcbl_net::Hello {
        protocol_version: COMPATIBILITY.protocol_version,
        engine_build_id: COMPATIBILITY.engine_build_id,
        schema_hash: COMPATIBILITY.schema_hash,
        generation,
        player: HELLO_PLAYER,
        session_token,
    })
}

/// Drain all messages from a transport, returning the payloads.
fn drain_payloads(transport: &mut InMemoryTransport) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    while let Ok(Some(msg)) = transport.recv() {
        out.push(msg.payload);
    }
    out
}

/// Complete a handshake and return the peer's end of the authenticated
/// channel, which is what lets a test send an ack the server will accept.
fn connect<T: Transport>(server: &mut Server<T>, peer: &mut InMemoryTransport) -> SessionCrypto {
    peer.send_reliable(Message::reliable(hello(1, None)))
        .unwrap();
    server.update(Duration::ZERO);
    server.update(TICK);

    let mut crypto = None;
    while let Some(msg) = peer.recv().unwrap() {
        if let Ok(HandshakeResult::Accept { resume_token, .. }) =
            crcbl_net::decode_handshake_result(&msg.payload)
        {
            crypto = Some(SessionCrypto::from_token(&resume_token));
        }
    }
    assert_eq!(server.session_state(), SessionState::Connected);
    crypto.expect("server must accept a matching hello")
}

fn send_sealed(peer: &mut InMemoryTransport, crypto: &mut SessionCrypto, payload: &[u8]) {
    let sealed = crypto.seal(payload).expect("counter space available");
    peer.send_unreliable(Message::unreliable(sealed)).unwrap();
}

fn ack(tick: u64) -> Vec<u8> {
    crcbl_net::encode_ack(SectorId::ZERO, TickId::from_raw(tick))
}

fn retain_ack_baselines<T: Transport>(
    server: &mut Server<T>,
    ticks: impl IntoIterator<Item = u64>,
) {
    for tick in ticks {
        let tick = TickId::from_raw(tick);
        server
            .peer
            .session
            .baseline_store_mut(SectorId::ZERO)
            .insert(
                Baseline::from_snapshot(tick, &[], Trust::Authenticated)
                    .expect("empty snapshot is valid"),
            );
    }
}

/// Serialise a world the way `emit_snapshot` does and return the wire
/// length of the keyframe it would emit.
///
/// Mirrors `collect_systems`: one synthetic `(0, entity_count)` entry per
/// system that does not replicate, the same replicated ids, and the same
/// delta wire format. The result is the encoded size before the seal.
fn keyframe_payload_len(world: &World) -> usize {
    let stats = Inspector::collect(world);
    let mut systems = Vec::new();
    for (system, stat) in world.schedule().iter().zip(stats.iter()) {
        let mut data = Vec::new();
        if !system.replicate(&mut data) {
            crcbl_net::encode_entity_entry(&mut data, 0, &(stat.entity_count as u32).to_le_bytes());
        }
        systems.push(crcbl_net::SystemSnapshot {
            system_id: replicated_system_id(system.name()),
            data,
        });
    }
    let baseline = Baseline::from_snapshot(TickId::from_raw(1), &systems, Trust::Authenticated)
        .expect("test world must serialise like a real one");
    let keyframe = DeltaCodec::encode_from_baseline(SectorId::ZERO, &baseline, None);
    crcbl_net::encode_delta(&keyframe)
        .expect("probe worlds stay below the encode cap")
        .len()
}

/// A world whose one system replicates real per-entity blobs, plus the
/// entities in it.
///
/// `System<T>` does not replicate, so a snapshot of one carries a synthetic
/// entity *count* and no ids at all — it cannot answer "which entity is on
/// the wire". `PhysicsSystem` publishes a transform per entity keyed by
/// entity bits, which is what a client decodes.
fn world_with_replicated_entities(n: usize) -> (World, Vec<crcbl_ecs::Entity>) {
    let mut world = World::new();
    let mut phys = crcbl_phys::PhysicsSystem::new();
    let entities: Vec<_> = (0..n).map(|_| world.spawn()).collect();
    for (i, &entity) in entities.iter().enumerate() {
        phys.set_transform(
            entity,
            crcbl_phys::Transform::from_position(glam::DVec3::new(i as f64, 0.0, 0.0)),
        );
    }
    world.register_system(Box::new(phys));
    (world, entities)
}

/// A [`GameModule`] that despawns `victim` on the first tick after the test
/// arms it.
///
/// Armed from outside rather than counting its own ticks, so a test says
/// exactly which `Server::update` call is the one that kills the entity
/// without having to know how the clock maps elapsed time onto ticks.
struct DespawnWhenArmed {
    victim: crcbl_ecs::Entity,
    armed: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl GameModule for DespawnWhenArmed {
    fn name(&self) -> &str {
        "despawn-when-armed"
    }

    fn register(&self, _world: &mut World) {}

    fn tick(&mut self, world: &mut World, _inputs: ClientInputs<'_>) {
        if self.armed.swap(false, std::sync::atomic::Ordering::Relaxed) {
            world.despawn(self.victim);
        }
    }
}

/// What one [`GameModule::tick`] call was handed, recorded from inside the
/// server's own tick.
///
/// Shared rather than read back off the module, because `set_module` moves
/// the module into the `Server` and nothing hands it back.
#[derive(Debug, Default)]
struct SeenInputs {
    /// One entry per tick the module ran: the frames of that tick.
    ticks: Vec<Vec<(TickId, Vec<u8>)>>,
    /// The drop count of the last tick's view.
    dropped: u32,
    /// The player the last tick's view named.
    player: Option<PlayerId>,
}

/// A [`GameModule`] that records the [`ClientInputs`] of every tick it runs.
struct RecordInputs {
    seen: std::sync::Arc<std::sync::Mutex<SeenInputs>>,
}

impl GameModule for RecordInputs {
    fn name(&self) -> &str {
        "record-inputs"
    }

    fn register(&self, _world: &mut World) {}

    fn tick(&mut self, _world: &mut World, inputs: ClientInputs<'_>) {
        let mut seen = self.seen.lock().expect("test module is not poisoned");
        seen.ticks.push(
            inputs
                .iter()
                .map(|(tick, data)| (tick, data.to_vec()))
                .collect(),
        );
        seen.dropped = inputs.dropped();
        seen.player = inputs.player();
    }
}

/// Attaches a [`RecordInputs`] module to `server` and returns what it sees.
fn record_inputs(
    server: &mut Server<InMemoryTransport>,
) -> std::sync::Arc<std::sync::Mutex<SeenInputs>> {
    let seen = std::sync::Arc::new(std::sync::Mutex::new(SeenInputs::default()));
    server.set_module(Box::new(RecordInputs {
        seen: std::sync::Arc::clone(&seen),
    }));
    seen
}

/// One `ClientToServer::Input` on the wire.
fn input(tick: u64, data: &[u8]) -> Vec<u8> {
    crcbl_net::encode_client_to_server(&crcbl_net::ClientToServer::Input {
        tick: TickId::from_raw(tick),
        data: data.to_vec(),
    })
}

/// Unseal and decode one snapshot payload the way a client does.
fn open_delta(crypto: &mut SessionCrypto, payload: &[u8]) -> crcbl_net::Delta {
    let opened = crypto.open(payload).expect("server seals its snapshots");
    crcbl_net::decode_delta(opened, Trust::Authenticated).expect("valid delta")
}

/// Every entity a client would hold state for after applying `delta`:
/// keyframe contents, newly added entities, and updated ones.
///
/// Unchanged entities are deliberately absent — they are not on the wire —
/// so this answers "does this packet describe entity X", which is the
/// question the despawn tests ask of it.
fn entities_described(delta: &crcbl_net::Delta) -> Vec<u64> {
    delta
        .systems
        .iter()
        .flat_map(|system| system.added.iter().chain(system.modified.iter()))
        .map(|entity| entity.entity_bits)
        .collect()
}

/// Every entity `delta` tombstones.
fn entities_removed(delta: &crcbl_net::Delta) -> Vec<u64> {
    delta
        .systems
        .iter()
        .flat_map(|system| system.removed.iter().copied())
        .collect()
}

// ── Construction ───────────────────────────────────────────────────────

#[test]
#[should_panic(expected = "engine_build_id and schema_hash must be non-zero")]
fn placeholder_compatibility_is_refused() {
    let (transport, _peer) = InMemoryTransport::pair();
    let _ = Server::try_new_with_compatibility(
        World::new(),
        transport,
        60,
        ProtocolCompatibility::DEFAULT,
    );
}

#[test]
fn world_timestep_matches_the_configured_tick_rate() {
    for tick_hz in [30u32, 60, 128] {
        let (transport, _peer) = InMemoryTransport::pair();
        let server =
            Server::try_new_with_compatibility(World::new(), transport, tick_hz, COMPATIBILITY)
                .expect("OS CSPRNG available");
        let expected = FrameClock::new(tick_hz).tick_dt_secs();
        assert!(
            (server.world().tick_dt() - expected).abs() < 1e-12,
            "at {tick_hz} Hz the world ticks at {}, not {expected}",
            server.world().tick_dt(),
        );
        assert_ne!(
            server.world().tick_dt(),
            World::DEFAULT_TICK_DT,
            "{tick_hz} Hz must not silently run at the 60 Hz default"
        );
    }
}

#[test]
fn server_starts_at_tick_zero_and_connected() {
    let (transport, _peer) = InMemoryTransport::pair();
    let server = server(World::new(), transport);
    assert_eq!(server.tick_id(), TickId::ZERO);
    assert!(server.is_connected());
}

// ── Session lifecycle ──────────────────────────────────────────────────

#[test]
fn failed_reconnect_accept_keeps_previous_credential() {
    let (transport, peer) = InMemoryTransport::pair();
    let mut server = server(World::new(), transport);
    server.peer.session.begin_handshake();
    server
        .peer
        .session
        .on_connected(COMPATIBILITY.engine_build_id, COMPATIBILITY.schema_hash);
    server
        .peer
        .session
        .on_disconnect(Duration::ZERO, &server.session_config);
    let token = server.peer.resume_token;
    drop(peer);

    server.handle_hello(crcbl_net::Hello {
        protocol_version: COMPATIBILITY.protocol_version,
        engine_build_id: COMPATIBILITY.engine_build_id,
        schema_hash: COMPATIBILITY.schema_hash,
        generation: 1,
        player: HELLO_PLAYER,
        session_token: Some(token),
    });

    assert_eq!(server.peer.session.state(), SessionState::Reconnecting);
    assert_eq!(server.peer.resume_token, token);
    assert_eq!(server.counters.processing_errors, 1);
}

#[test]
fn rotating_session_clears_baselines_acks_and_the_session_key() {
    let (transport, _peer) = InMemoryTransport::pair();
    let mut server = server(World::new(), transport);
    let old_session_id = server.peer.session.session_id();
    let old_token = server.peer.resume_token;
    let tick = TickId::from_raw(1);
    retain_ack_baselines(&mut server, [1]);
    server.peer.session.handle_ack(SectorId::ZERO, tick);
    server.peer.adopt_session_key();

    server.rotate_session().expect("OS CSPRNG available");

    assert_ne!(server.peer.session.session_id(), old_session_id);
    assert_ne!(server.peer.resume_token, old_token);
    assert_eq!(server.peer.session.last_acked_tick(SectorId::ZERO), None);
    assert!(server.peer.session.baseline_store(SectorId::ZERO).is_none());
    assert!(server.peer.session_crypto.is_none());
}

// ── Tick loop ──────────────────────────────────────────────────────────

#[test]
fn update_with_no_elapsed_time_does_nothing() {
    let (transport, _peer) = InMemoryTransport::pair();
    let mut server = server(World::new(), transport);
    assert_eq!(server.update(Duration::ZERO), 0);
    assert_eq!(server.tick_id(), TickId::ZERO);
}

#[test]
fn update_runs_ticks_for_elapsed_time() {
    let (transport, _peer) = InMemoryTransport::pair();
    let mut server = server(world_with_one_entity(), transport);

    server.update(Duration::ZERO);
    assert_eq!(server.update(TICK), 1);
    assert_eq!(server.tick_id(), TickId::from_raw(1));

    let stats = Inspector::collect(server.world());
    assert_eq!(stats.len(), 1);
    assert_eq!(stats[0].entity_count, 1);
}

#[test]
fn tick_loop_with_no_inputs_does_not_panic() {
    let (transport, _peer) = InMemoryTransport::pair();
    let mut server = server(world_with_one_entity(), transport);

    server.update(Duration::ZERO);
    assert_eq!(server.update(5 * TICK), 5);
    assert_eq!(server.tick_id(), TickId::from_raw(5));
}

// ── Client input ───────────────────────────────────────────────────────

/// The tick the first `update` after [`connect`] runs, which a test's
/// input targets to reach that tick's module.
const FIRST_TICK_AFTER_CONNECT: u64 = 2;

/// **The bytes a client sealed reach the module.** The frame goes over the
/// transport, through the session MAC, and out the other side with the tick
/// the client stamped it with and the payload it carried — a server that
/// decoded it only to drop it hands the module an empty view. The view
/// names the player the session's hello did.
#[test]
fn a_sealed_input_frame_reaches_the_module_with_its_tick_and_bytes() {
    let (transport, mut peer) = InMemoryTransport::pair();
    let mut server = server(world_with_one_entity(), transport);
    let mut crypto = connect(&mut server, &mut peer);
    let seen = record_inputs(&mut server);

    send_sealed(
        &mut peer,
        &mut crypto,
        &input(FIRST_TICK_AFTER_CONNECT, &[7, 8, 9]),
    );
    assert_eq!(server.update(2 * TICK), 1);

    let seen = seen.lock().expect("test module is not poisoned");
    assert_eq!(
        seen.ticks,
        vec![vec![(
            TickId::from_raw(FIRST_TICK_AFTER_CONNECT),
            vec![7, 8, 9]
        )]],
        "the module was handed {:?}",
        seen.ticks,
    );
    assert_eq!(seen.dropped, 0);
    assert_eq!(seen.player, Some(HELLO_PLAYER));
    assert_eq!(server.processing_error_count(), 0);
    assert_eq!(server.dropped_input_count(), 0);
    assert_eq!(server.late_input_count(), 0);
}

/// **A frame is offered to the tick it targets and then it is gone.**
/// The tick after sees nothing of it.
#[test]
fn an_input_frame_is_cleared_after_the_tick_that_was_offered_it() {
    let (transport, mut peer) = InMemoryTransport::pair();
    let mut server = server(world_with_one_entity(), transport);
    let mut crypto = connect(&mut server, &mut peer);
    let seen = record_inputs(&mut server);

    send_sealed(
        &mut peer,
        &mut crypto,
        &input(FIRST_TICK_AFTER_CONNECT, &[7]),
    );
    assert_eq!(server.update(2 * TICK), 1);
    assert_eq!(server.update(3 * TICK), 1);

    let seen = seen.lock().expect("test module is not poisoned");
    assert_eq!(seen.ticks.len(), 2, "two ticks must have run");
    assert_eq!(seen.ticks[0].len(), 1);
    assert!(
        seen.ticks[1].is_empty(),
        "the second tick was handed {:?} again",
        seen.ticks[1],
    );
}

/// **An early frame waits for its tick.** Read two ticks ahead of the
/// one it targets, it reaches neither of those ticks' modules and does
/// reach its own — and is neither late nor refused.
#[test]
fn an_early_input_frame_is_held_until_the_tick_it_targets() {
    const AHEAD: u64 = 2;

    let (transport, mut peer) = InMemoryTransport::pair();
    let mut server = server(world_with_one_entity(), transport);
    let mut crypto = connect(&mut server, &mut peer);
    let seen = record_inputs(&mut server);

    let target = FIRST_TICK_AFTER_CONNECT + AHEAD;
    send_sealed(&mut peer, &mut crypto, &input(target, &[5]));
    server.update(Duration::from_nanos(TICK.as_nanos() as u64 * (AHEAD + 2)));

    let seen = seen.lock().expect("test module is not poisoned");
    assert_eq!(
        seen.ticks,
        vec![vec![], vec![], vec![(TickId::from_raw(target), vec![5])]],
    );
    assert_eq!(server.late_input_count(), 0);
    assert_eq!(server.early_input_count(), 0);
}

/// **A late frame applies on the next tick there is, and is counted.**
/// One targeting a tick that has already run reaches the tick about to,
/// carrying the tick its client stamped on it.
#[test]
fn a_late_input_frame_applies_on_the_next_tick_and_is_counted() {
    let (transport, mut peer) = InMemoryTransport::pair();
    let mut server = server(world_with_one_entity(), transport);
    let mut crypto = connect(&mut server, &mut peer);
    let seen = record_inputs(&mut server);

    let gone = FIRST_TICK_AFTER_CONNECT - 1;
    send_sealed(&mut peer, &mut crypto, &input(gone, &[3]));
    assert_eq!(server.update(2 * TICK), 1);

    let seen = seen.lock().expect("test module is not poisoned");
    assert_eq!(seen.ticks, vec![vec![(TickId::from_raw(gone), vec![3])]]);
    assert_eq!(server.late_input_count(), 1);
    assert_eq!(server.peer_stats().late_inputs, 1);
    assert_eq!(server.early_input_count(), 0);
}

/// **A frame further ahead than the server holds is refused and
/// counted**, and no tick up to the one it named is handed it.
#[test]
fn an_input_frame_past_the_horizon_is_refused_and_counted() {
    let (transport, mut peer) = InMemoryTransport::pair();
    let mut server = server(world_with_one_entity(), transport);
    let mut crypto = connect(&mut server, &mut peer);
    let seen = record_inputs(&mut server);

    let horizon = input_buffer::horizon_ticks(server.clock.tick_dt());
    let beyond = FIRST_TICK_AFTER_CONNECT + horizon + 1;
    send_sealed(&mut peer, &mut crypto, &input(beyond, &[1]));
    let ticks_to_beyond = beyond - FIRST_TICK_AFTER_CONNECT + 1;
    for elapsed in 2..=ticks_to_beyond + 1 {
        server.update(Duration::from_nanos(TICK.as_nanos() as u64 * elapsed));
    }

    let seen = seen.lock().expect("test module is not poisoned");
    assert_eq!(seen.ticks.len() as u64, ticks_to_beyond);
    assert!(seen.ticks.iter().all(Vec::is_empty), "{:?}", seen.ticks);
    assert_eq!(server.early_input_count(), 1);
    assert_eq!(server.peer_stats().early_inputs, 1);
    assert_eq!(server.late_input_count(), 0);
}

/// **The cap is what a peer cannot spend past.** One tick's worth of
/// frames past [`MAX_CLIENT_INPUTS_PER_TICK`] is refused: the module sees
/// exactly the cap, in the order they were sent, and both the view and the
/// server's counter say how many were dropped.
#[test]
fn input_past_the_per_tick_cap_is_refused_and_counted() {
    const EXCESS: usize = 3;

    let (transport, mut peer) = InMemoryTransport::pair();
    let mut server = server(world_with_one_entity(), transport);
    let mut crypto = connect(&mut server, &mut peer);
    let seen = record_inputs(&mut server);

    for i in 0..MAX_CLIENT_INPUTS_PER_TICK + EXCESS {
        send_sealed(
            &mut peer,
            &mut crypto,
            &input(FIRST_TICK_AFTER_CONNECT, &[i as u8]),
        );
    }
    assert_eq!(server.update(2 * TICK), 1);

    let seen = seen.lock().expect("test module is not poisoned");
    let frames = seen.ticks.first().expect("the module ran a tick");
    assert_eq!(
        frames.len(),
        MAX_CLIENT_INPUTS_PER_TICK,
        "the module was handed {} frames",
        frames.len(),
    );
    // The *first* frames sent, not the last: the cap refuses the newest.
    assert_eq!(frames[0].1, [0]);
    assert_eq!(
        frames[MAX_CLIENT_INPUTS_PER_TICK - 1].1,
        [MAX_CLIENT_INPUTS_PER_TICK as u8 - 1],
    );
    assert_eq!(seen.dropped, EXCESS as u32, "the view must say it dropped");
    assert_eq!(server.dropped_input_count(), EXCESS as u64);
    // The refused frames are not errors: the peer sent well-formed input
    // and this server chose not to hold it.
    assert_eq!(server.processing_error_count(), 0);
}

/// A malformed input frame still costs the peer its error budget, and
/// reaches no module.
#[test]
fn a_malformed_input_frame_counts_as_an_error_and_queues_nothing() {
    let (transport, mut peer) = InMemoryTransport::pair();
    let mut server = server(world_with_one_entity(), transport);
    let mut crypto = connect(&mut server, &mut peer);
    let seen = record_inputs(&mut server);

    // The tag of an input, then a truncated body.
    send_sealed(&mut peer, &mut crypto, &[crcbl_net::codec::INPUT_TAG, 1, 2]);
    assert_eq!(server.update(2 * TICK), 1);

    assert_eq!(server.processing_error_count(), 1);
    let seen = seen.lock().expect("test module is not poisoned");
    assert_eq!(seen.ticks, vec![Vec::new()]);
}

/// A command is not queued as input: it is not per-tick state, and
/// queueing one would hand the module a frame no client meant as one. A
/// `Server` keeps no simulation variables, so the console set is answered
/// with a refusal rather than left unanswered.
#[test]
fn a_command_is_not_queued_as_input_and_a_console_set_is_refused() {
    let (transport, mut peer) = InMemoryTransport::pair();
    let mut server = server(world_with_one_entity(), transport);
    let mut crypto = connect(&mut server, &mut peer);
    let seen = record_inputs(&mut server);

    let set = crcbl_net::ConsoleSet {
        name: "sv_spin_rate".to_owned(),
        value: "2".to_owned(),
    };
    let command = crcbl_net::encode_client_to_server(&crcbl_net::ClientToServer::Command {
        data: crcbl_net::encode_console_set(&set).expect("short enough"),
    });
    send_sealed(&mut peer, &mut crypto, &command);
    assert_eq!(server.update(2 * TICK), 1);

    assert_eq!(server.processing_error_count(), 0);
    let seen = seen.lock().expect("test module is not poisoned");
    assert_eq!(seen.ticks, vec![Vec::new()]);

    let mut replies = Vec::new();
    while let Some(msg) = peer.recv().unwrap() {
        if msg.kind != MessageKind::Reliable {
            continue;
        }
        let opened = crypto.open(&msg.payload).expect("sealed by the server");
        if opened.first() == Some(&crcbl_net::codec::CONSOLE_REPLY_TAG) {
            replies.push(crcbl_net::decode_console_reply(opened).expect("well formed"));
        }
    }
    assert_eq!(
        replies,
        [crcbl_net::ConsoleReply {
            name: set.name,
            value: set.value,
            outcome: crcbl_net::ConsoleOutcome::Refused(SERVER_TAKES_NO_SIM_SETS.to_owned()),
        }]
    );
}

/// A `Server` serves no scene, so an edit is refused as not editable, by
/// the request's own id, and costs the peer nothing; an edit envelope that
/// will not decode has no id to answer and is counted instead.
#[test]
fn an_edit_is_refused_as_not_editable_and_a_malformed_one_is_counted() {
    let (transport, mut peer) = InMemoryTransport::pair();
    let mut server = server(world_with_one_entity(), transport);
    let mut crypto = connect(&mut server, &mut peer);

    let edit =
        |data| crcbl_net::encode_client_to_server(&crcbl_net::ClientToServer::Command { data });
    let request = crcbl_net::EditRequest {
        request_id: 41,
        gesture: None,
        op: vec![1, 1],
    };
    send_sealed(
        &mut peer,
        &mut crypto,
        &edit(crcbl_net::encode_edit_request(&request).expect("short enough")),
    );
    assert_eq!(server.update(2 * TICK), 1);
    assert_eq!(server.processing_error_count(), 0);

    let mut replies = Vec::new();
    while let Some(msg) = peer.recv().unwrap() {
        if msg.kind != MessageKind::Reliable {
            continue;
        }
        let opened = crypto.open(&msg.payload).expect("sealed by the server");
        if opened.first() == Some(&crcbl_net::codec::EDIT_REPLY_TAG) {
            replies.push(crcbl_net::decode_edit_reply(opened).expect("well formed"));
        }
    }
    assert_eq!(replies, [peer::not_serving_edits(&request)]);
    assert!(matches!(
        replies[0].outcome,
        crcbl_net::EditOutcome::Refused {
            reason: crcbl_net::EditRefusal::NOT_EDITABLE,
            ..
        }
    ));

    send_sealed(
        &mut peer,
        &mut crypto,
        &edit(vec![crcbl_net::edit::EDIT_KIND, 1, 2]),
    );
    assert_eq!(server.update(3 * TICK), 1);
    assert_eq!(server.processing_error_count(), 1);
}

/// **A `Server` refuses a scene fetch as not editable**, by the fetch's
/// own id, as it refuses an edit: there is no scene to fetch.
#[test]
fn a_scene_fetch_is_refused_as_not_editable() {
    let (transport, mut peer) = InMemoryTransport::pair();
    let mut server = server(world_with_one_entity(), transport);
    let mut crypto = connect(&mut server, &mut peer);

    let fetch = crcbl_net::encode_client_to_server(&crcbl_net::ClientToServer::Command {
        data: crcbl_net::encode_scene_fetch(52),
    });
    send_sealed(&mut peer, &mut crypto, &fetch);
    assert_eq!(server.update(2 * TICK), 1);
    assert_eq!(server.processing_error_count(), 0);

    let mut replies = Vec::new();
    while let Some(msg) = peer.recv().unwrap() {
        if msg.kind != MessageKind::Reliable {
            continue;
        }
        let opened = crypto.open(&msg.payload).expect("sealed by the server");
        if opened.first() == Some(&crcbl_net::codec::SCENE_REPLY_TAG) {
            replies.push(crcbl_net::decode_scene_reply(opened).expect("well formed"));
        }
    }
    assert_eq!(replies, [peer::not_serving_scene(52)]);
    assert!(matches!(
        replies[0].outcome,
        crcbl_net::SceneOutcome::Refused {
            reason: crcbl_net::EditRefusal::NOT_EDITABLE,
            ..
        }
    ));
}

/// A command whose data is no console set costs the peer its error
/// budget, as a malformed input frame does.
#[test]
fn a_malformed_command_counts_as_an_error() {
    let (transport, mut peer) = InMemoryTransport::pair();
    let mut server = server(world_with_one_entity(), transport);
    let mut crypto = connect(&mut server, &mut peer);

    let command = crcbl_net::encode_client_to_server(&crcbl_net::ClientToServer::Command {
        data: vec![crcbl_net::command::CONSOLE_SET_KIND, 2, b'a'],
    });
    send_sealed(&mut peer, &mut crypto, &command);
    assert_eq!(server.update(2 * TICK), 1);

    assert_eq!(server.processing_error_count(), 1);
}

// ── Snapshot emission ──────────────────────────────────────────────────

#[test]
fn snapshots_are_sealed_and_delta_encodable() {
    let (server_transport, mut peer) = InMemoryTransport::pair();
    let mut server = server(world_with_one_entity(), server_transport);
    let mut crypto = connect(&mut server, &mut peer);

    server.update(2 * TICK);

    let msg = peer.recv().unwrap().unwrap();
    assert_eq!(msg.kind, MessageKind::Unreliable);
    assert_eq!(msg.payload.first(), Some(&AUTH_TAG));
    let payload = crypto
        .open(&msg.payload)
        .expect("server seals its snapshots");
    assert!(
        crcbl_net::decode_delta(payload, Trust::Authenticated).is_ok(),
        "snapshot payload must decode as Delta"
    );
}

#[test]
fn multiple_ticks_produce_multiple_snapshots() {
    let (server_transport, mut peer) = InMemoryTransport::pair();
    let mut server = server(world_with_one_entity(), server_transport);
    connect(&mut server, &mut peer);

    server.update(4 * TICK);

    assert_eq!(drain_payloads(&mut peer).len(), 3);
}

#[test]
fn a_snapshot_never_carries_an_entity_the_module_destroyed_on_that_tick() {
    // `World::despawn` only marks, and `World::tick` sweeps before
    // `GameModule::tick` runs — so the tick's snapshot used to serialise
    // the module's freshly destroyed entities out of storage that had not
    // been swept yet, and a client was told about entities the server no
    // longer had.
    let (world, entities) = world_with_replicated_entities(2);
    let (survivor, victim) = (entities[0], entities[1]);

    let (transport, mut peer) = InMemoryTransport::pair();
    let mut server = server(world, transport);
    let armed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    server.set_module(Box::new(DespawnWhenArmed {
        victim,
        armed: std::sync::Arc::clone(&armed),
    }));
    let mut crypto = connect(&mut server, &mut peer);

    server.update(2 * TICK);
    drain_payloads(&mut peer);

    armed.store(true, std::sync::atomic::Ordering::Relaxed);
    server.update(3 * TICK);

    let payloads = drain_payloads(&mut peer);
    assert_eq!(payloads.len(), 1, "one tick ran, so one snapshot was sent");
    let delta = open_delta(&mut crypto, &payloads[0]);
    let described = entities_described(&delta);
    assert!(
        described.contains(&survivor.to_bits()),
        "the snapshot describes {described:?}, which does not include the \
             surviving entity {:#x} — the check below would pass vacuously",
        survivor.to_bits(),
    );
    assert!(
        !described.contains(&victim.to_bits()),
        "the snapshot for tick {:?} describes entity {:#x}, which the module \
             destroyed on that tick",
        delta.tick,
        victim.to_bits(),
    );
}

#[test]
fn a_module_despawn_reaches_the_client_as_a_tombstone_on_the_same_tick() {
    // **Removals are replicated explicitly.** A snapshot delta-encoded
    // against a baseline the client acked carries the destroyed entity in
    // `SystemDelta::removed`; absence is the encoding only in a keyframe,
    // which has no baseline to tombstone against. This test acks every
    // snapshot so the server stays on the delta path, and asserts the
    // tombstone arrives on the tick the module despawned — not a tick
    // later, and never with the entity silently gone from a snapshot that
    // says nothing about it.
    let (world, entities) = world_with_replicated_entities(2);
    let victim = entities[1];

    let (transport, mut peer) = InMemoryTransport::pair();
    let mut server = server(world, transport);
    let armed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    server.set_module(Box::new(DespawnWhenArmed {
        victim,
        armed: std::sync::Arc::clone(&armed),
    }));
    let mut crypto = connect(&mut server, &mut peer);

    // Tick 2: the keyframe that puts both entities in the client's baseline.
    server.update(2 * TICK);
    let payloads = drain_payloads(&mut peer);
    assert_eq!(payloads.len(), 1);
    let keyframe = open_delta(&mut crypto, &payloads[0]);
    assert!(keyframe.is_keyframe);
    assert!(
        entities_described(&keyframe).contains(&victim.to_bits()),
        "the entity has to be replicated before its removal can be"
    );
    send_sealed(
        &mut peer,
        &mut crypto,
        &crcbl_net::encode_ack(SectorId::ZERO, keyframe.tick),
    );

    // Tick 3: nothing died, so the delta tombstones nothing.
    server.update(3 * TICK);
    let payloads = drain_payloads(&mut peer);
    assert_eq!(payloads.len(), 1);
    let quiet = open_delta(&mut crypto, &payloads[0]);
    assert!(
        !quiet.is_keyframe,
        "the acked baseline must put the server on the delta path"
    );
    assert!(
        entities_removed(&quiet).is_empty(),
        "tick {:?} removed {:?} with nothing despawned",
        quiet.tick,
        entities_removed(&quiet),
    );
    send_sealed(
        &mut peer,
        &mut crypto,
        &crcbl_net::encode_ack(SectorId::ZERO, quiet.tick),
    );

    // Tick 4: the module destroys the entity, and this tick's delta is what
    // tells the client so.
    armed.store(true, std::sync::atomic::Ordering::Relaxed);
    server.update(4 * TICK);
    let payloads = drain_payloads(&mut peer);
    assert_eq!(payloads.len(), 1);
    let despawn = open_delta(&mut crypto, &payloads[0]);
    assert!(!despawn.is_keyframe);
    assert_eq!(
        entities_removed(&despawn),
        vec![victim.to_bits()],
        "tick {:?} must tombstone the destroyed entity and nothing else",
        despawn.tick,
    );
    assert!(
        !entities_described(&despawn).contains(&victim.to_bits()),
        "the same packet must not also carry state for it"
    );

    // And it stays gone: the next tick says nothing more about it.
    send_sealed(
        &mut peer,
        &mut crypto,
        &crcbl_net::encode_ack(SectorId::ZERO, despawn.tick),
    );
    server.update(5 * TICK);
    let payloads = drain_payloads(&mut peer);
    assert_eq!(payloads.len(), 1);
    let after = open_delta(&mut crypto, &payloads[0]);
    assert!(entities_removed(&after).is_empty());
    assert!(!entities_described(&after).contains(&victim.to_bits()));
    assert_eq!(server.processing_error_count(), 0);
    assert_eq!(server.auth_failure_count(), 0);
}

/// Move `entity`'s transform in the server's physics system.
fn place<T: Transport>(
    server: &mut Server<T>,
    entity: crcbl_ecs::Entity,
    transform: crcbl_phys::Transform,
) {
    server
        .world_mut()
        .schedule_mut()
        .iter_mut()
        .find_map(|s| s.as_any_mut().downcast_mut::<crcbl_phys::PhysicsSystem>())
        .expect("physics system registered")
        .set_transform(entity, transform);
}

/// **A sub-quantum move ships nothing; a supra-quantum one ships.** The
/// server compares encoded bytes against the acked baseline, and physics
/// quantizes before that comparison, so a wobble under the quantum is no
/// change on the wire — the whole reason to quantize before the diff.
#[test]
fn a_move_under_the_quantum_ships_nothing_and_one_over_it_ships() {
    let q = crcbl_phys::Transform::WIRE_POSITION.quantum();
    let (world, entities) = world_with_replicated_entities(2);
    let moved = entities[0];
    let (transport, mut peer) = InMemoryTransport::pair();
    let mut server = server(world, transport);
    let mut crypto = connect(&mut server, &mut peer);

    let mut described_after = |server: &mut Server<InMemoryTransport>, tick: u32| {
        server.update(tick * TICK);
        let payloads = drain_payloads(&mut peer);
        assert_eq!(payloads.len(), 1);
        let delta = open_delta(&mut crypto, &payloads[0]);
        send_sealed(
            &mut peer,
            &mut crypto,
            &crcbl_net::encode_ack(SectorId::ZERO, delta.tick),
        );
        (delta.is_keyframe, entities_described(&delta))
    };

    let (keyframe, _) = described_after(&mut server, 2);
    assert!(keyframe);

    let at = |x: f64| crcbl_phys::Transform::from_position(glam::DVec3::new(x, 0.0, 0.0));
    place(&mut server, moved, at(q / 4.0));
    let (keyframe, described) = described_after(&mut server, 3);
    assert!(!keyframe, "on the delta path");
    assert!(
        described.is_empty(),
        "a quarter quantum shipped {described:?}"
    );

    place(&mut server, moved, at(q));
    let (_, described) = described_after(&mut server, 4);
    assert_eq!(described, vec![moved.to_bits()], "a whole quantum ships");
    assert_eq!(server.processing_error_count(), 0);
}

/// `count` transforms off the quantization grid, each turned a little, as
/// `(entity bits, transform)`.
fn scattered_transforms(count: u64) -> Vec<(u64, crcbl_phys::Transform)> {
    (1..=count)
        .map(|i| {
            let f = i as f64;
            let transform = crcbl_phys::Transform::new(
                glam::DVec3::new(f * 1.37, 0.51 - f * 0.13, f * 0.29),
                crcbl_phys::rotation_from_scaled_axis(glam::DVec3::new(0.1, f * 0.01, 0.3)),
            );
            ((1 << 32) | i, transform)
        })
        .collect()
}

/// The keyframe a physics system replicating `transforms`, each encoded
/// by `encode`, would produce.
fn physics_keyframe(
    transforms: &[(u64, crcbl_phys::Transform)],
    encode: impl Fn(&crcbl_phys::Transform, &mut Vec<u8>),
) -> crcbl_net::Delta {
    let mut data = Vec::new();
    for (bits, transform) in transforms {
        let mut component = Vec::new();
        encode(transform, &mut component);
        crcbl_net::encode_entity_entry(&mut data, *bits, &component);
    }
    let systems = [crcbl_net::SystemSnapshot {
        system_id: replicated_system_id(crcbl_phys::PhysicsSystem::NAME),
        data,
    }];
    let baseline = Baseline::from_snapshot(TickId::from_raw(1), &systems, Trust::Authenticated)
        .expect("a valid snapshot");
    DeltaCodec::encode_from_baseline(SectorId::ZERO, &baseline, None)
}

/// **Quantized transforms make a smaller snapshot, and more of them fit a
/// datagram.** The same scene encoded both ways: exactly (the form every
/// transform took before quantization) and as `PhysicsSystem::replicate`
/// now writes it. The factor and the per-datagram counts are printed,
/// since they are what the backlog records.
#[test]
fn quantized_transforms_shrink_a_snapshot_and_fit_more_entities_a_datagram() {
    const ENTITIES: u64 = 200;
    let scene = scattered_transforms(ENTITIES);

    let exact = physics_keyframe(&scene, crcbl_phys::Transform::encode);
    let quantized = physics_keyframe(&scene, crcbl_phys::Transform::encode_wire);
    let exact_len = crcbl_net::encode_delta(&exact).unwrap().len();
    let quantized_len = crcbl_net::encode_delta(&quantized).unwrap().len();

    // And the helper builds what the server really writes.
    let mut world = World::new();
    let mut phys = crcbl_phys::PhysicsSystem::new();
    let entities: Vec<_> = (0..ENTITIES).map(|_| world.spawn()).collect();
    for (entity, (_, transform)) in entities.iter().zip(&scene) {
        phys.set_transform(*entity, *transform);
    }
    world.register_system(Box::new(phys));
    assert_eq!(keyframe_payload_len(&world), quantized_len);

    let factor = exact_len as f64 / quantized_len as f64;
    println!(
        "{ENTITIES} transforms: {exact_len} bytes exact, {quantized_len} quantized, \
             {factor:.2}x smaller"
    );
    assert!(
        factor > 2.0,
        "quantization must more than halve a transform snapshot, got {factor:.2}x"
    );

    let budget = crcbl_net::snapshot_budget(crcbl_net::reliable::MAX_UNRELIABLE_PAYLOAD);
    let packed = |delta: crcbl_net::Delta| {
        let fitted = crcbl_net::PriorityAccumulator::new()
            .fit(delta, budget, |_, _| crcbl_net::DEFAULT_RELEVANCE)
            .expect("one transform fits a datagram");
        ENTITIES as usize - fitted.shed
    };
    let (exact_packed, quantized_packed) = (packed(exact), packed(quantized));
    println!(
        "a {budget}-byte datagram budget holds {exact_packed} exact transforms, \
             {quantized_packed} quantized"
    );
    assert!(
        quantized_packed > 2 * exact_packed,
        "{quantized_packed} quantized against {exact_packed} exact"
    );
}

#[test]
fn replicated_system_ids_follow_the_name_not_the_schedule_position() {
    let build = |names: &[&str]| {
        let mut world = World::new();
        for name in names {
            world.register_system(Box::new(System::<f32>::new(*name)));
        }
        let (transport, mut peer) = InMemoryTransport::pair();
        let mut server = server(world, transport);
        let mut crypto = connect(&mut server, &mut peer);
        server.update(2 * TICK);
        let msg = peer.recv().unwrap().unwrap();
        let payload = crypto.open(&msg.payload).expect("sealed snapshot");
        let mut ids: Vec<u32> = crcbl_net::decode_delta(payload, Trust::Authenticated)
            .expect("valid delta")
            .systems
            .iter()
            .map(|system| system.system_id)
            .collect();
        ids.sort_unstable();
        ids
    };

    // Registering a new system first used to shift every later system's
    // replicated id by one, so the client applied one system's blobs into
    // another's baseline.
    let before = build(&["physics", "render"]);
    let after = build(&["audio", "physics", "render"]);
    assert_eq!(before.len(), 2);
    assert_eq!(after.len(), 3);
    for id in &before {
        assert!(
            after.contains(id),
            "system id {id} changed when an unrelated system was registered"
        );
    }
}

#[test]
fn colliding_system_names_refuse_to_replicate() {
    let mut world = World::new();
    world.register_system(Box::new(System::<f32>::new("duplicate")));
    world.register_system(Box::new(System::<f32>::new("duplicate")));
    let (transport, mut peer) = InMemoryTransport::pair();
    let mut server = server(world, transport);
    connect(&mut server, &mut peer);

    server.update(2 * TICK);

    assert!(
        drain_payloads(&mut peer).is_empty(),
        "a snapshot whose system ids collide must not be sent at all"
    );
    assert_eq!(server.processing_error_count(), 1);
}

/// An in-memory transport that measures a link: what a netgraph would
/// read through [`Server::peer_link_stats`].
struct Measured(InMemoryTransport);

/// The figures [`Measured`] reports.
fn measured_link() -> EndpointStats {
    EndpointStats {
        rtt: Some(Duration::from_millis(9)),
        rtt_variance: Duration::from_millis(2),
        packets_acked: 40,
        packets_lost: 3,
        ..EndpointStats::default()
    }
}

impl Transport for Measured {
    fn send_reliable(&mut self, msg: Message) -> Result<(), crcbl_net::TransportError> {
        self.0.send_reliable(msg)
    }

    fn send_unreliable(&mut self, msg: Message) -> Result<(), crcbl_net::TransportError> {
        self.0.send_unreliable(msg)
    }

    fn recv(&mut self) -> Result<Option<Message>, crcbl_net::TransportError> {
        self.0.recv()
    }

    fn is_connected(&self) -> bool {
        self.0.is_connected()
    }

    fn link_stats(&self) -> Option<EndpointStats> {
        Some(measured_link())
    }
}

/// **The server reads its client's link through its transport**: what a
/// measuring transport reports, and nothing over one that measures
/// nothing — an in-memory pair — rather than zeros read as a perfect
/// link.
#[test]
fn the_peer_link_stats_are_the_transports() {
    let (transport, mut peer) = InMemoryTransport::pair();
    let mut measured = server(world_with_one_entity(), Measured(transport));
    connect(&mut measured, &mut peer);
    assert_eq!(measured.peer_link_stats(), Some(measured_link()));

    let (transport, _peer) = InMemoryTransport::pair();
    assert_eq!(
        server(world_with_one_entity(), transport).peer_link_stats(),
        None
    );
}

/// An in-memory transport whose unreliable channel takes less than it
/// reports — the transport bug the conformance suite's
/// `the_unreliable_limit_it_reports_is_one_it_accepts` catches, kept here
/// because it is the one way a fitted snapshot still meets a refusal.
struct Understated {
    inner: InMemoryTransport,
    accepts: usize,
}

impl Transport for Understated {
    fn send_reliable(&mut self, msg: Message) -> Result<(), crcbl_net::TransportError> {
        self.inner.send_reliable(msg)
    }

    fn send_unreliable(&mut self, msg: Message) -> Result<(), crcbl_net::TransportError> {
        if msg.payload.len() > self.accepts {
            return Err(crcbl_net::TransportError::MessageTooLarge {
                size: msg.payload.len(),
                limit: self.accepts,
            });
        }
        self.inner.send_unreliable(msg)
    }

    fn recv_reliable(&mut self) -> Result<Option<Message>, crcbl_net::TransportError> {
        self.inner.recv_reliable()
    }

    fn recv(&mut self) -> Result<Option<Message>, crcbl_net::TransportError> {
        self.inner.recv()
    }

    fn is_connected(&self) -> bool {
        self.inner.is_connected()
    }
}

#[test]
fn a_snapshot_the_transport_refuses_is_not_retained_as_a_baseline() {
    // `System<T>` does not replicate, so every system costs a fixed 32
    // wire bytes (16-byte system header + one synthetic 16-byte entity):
    // far past what this transport takes, and far under what it reports,
    // so the snapshot is fitted to the reported limit and then refused.
    const ACCEPTS: usize = 256;
    let mut world = World::new();
    for i in 0..64 {
        world.register_system(Box::new(System::<f32>::new(format!("position_{i}"))));
    }
    assert!(keyframe_payload_len(&world) + AUTH_OVERHEAD > ACCEPTS);
    let (inner, mut peer) = InMemoryTransport::pair();
    let transport = Understated {
        inner,
        accepts: ACCEPTS,
    };
    let mut server = server(world, transport);
    let mut crypto = connect(&mut server, &mut peer);

    // The client acks tick 1, whose retained baseline is empty; the next
    // delta is the whole world, which the transport refuses.
    retain_ack_baselines(&mut server, [1]);
    send_sealed(&mut peer, &mut crypto, &ack(1));
    server.update(2 * TICK);

    assert_eq!(server.processing_error_count(), 1);
    assert_eq!(server.counters.oversized_snapshots, 1);
    assert_eq!(
        server
            .counters
            .last_oversized_snapshot
            .map(|refused| refused.limit),
        Some(ACCEPTS),
        "the refusal names the limit the transport gave"
    );
    let emitted_tick = server.tick_id();
    let store = server.peer.session.baseline_store(SectorId::ZERO).unwrap();
    assert!(
        store.get(emitted_tick).is_none(),
        "a snapshot the transport dropped must not become the next delta's \
             baseline (tick {emitted_tick} was retained)"
    );
    assert!(
        store.get(TickId::from_raw(1)).is_some(),
        "the client's acked baseline must survive"
    );
}

#[test]
fn a_snapshot_past_the_transport_limit_is_fitted_and_retains_what_it_sent() {
    // A delta in (MAX_IN_MEMORY_MESSAGE_BYTES - AUTH_OVERHEAD,
    // MAX_IN_MEMORY_MESSAGE_BYTES] seals to more than the transport
    // accepts. It used to be refused outright; now the budget holds back
    // what does not fit, sends the rest, and retains the baseline the
    // client will hold — not the full state, or the next delta would call
    // the held-back entities unchanged.
    //
    // `System<T>` does not replicate, so every system costs a fixed 32
    // wire bytes (16-byte system header + one synthetic 16-byte entity);
    // the size knob is the system count.
    const FIXTURE_SYSTEMS: usize = 2046;

    // The full fixture's delta exceeds the encode cap once it leaves room
    // for the seal, so the encoder cannot measure it directly. Measure the
    // real per-system wire cost on small worlds and extrapolate.
    let probe_len = |count: usize| {
        let mut world = World::new();
        for i in 0..count {
            world.register_system(Box::new(System::<f32>::new(format!("position_{i}"))));
        }
        keyframe_payload_len(&world)
    };
    let one_system = probe_len(1);
    let per_system_bytes = probe_len(2) - one_system;
    assert_eq!(
        per_system_bytes, 32,
        "a non-replicating system must cost 16 header + 12 entry + 4 count bytes"
    );
    let fixture_len = one_system + per_system_bytes * (FIXTURE_SYSTEMS - 1);
    assert!(
        fixture_len > MAX_IN_MEMORY_MESSAGE_BYTES - AUTH_OVERHEAD
            && fixture_len <= MAX_IN_MEMORY_MESSAGE_BYTES,
        "fixture delta of {fixture_len} bytes must fall in the drop window \
             ({}, {}]",
        MAX_IN_MEMORY_MESSAGE_BYTES - AUTH_OVERHEAD,
        MAX_IN_MEMORY_MESSAGE_BYTES,
    );

    let mut world = World::new();
    for i in 0..FIXTURE_SYSTEMS {
        world.register_system(Box::new(System::<f32>::new(format!("position_{i}"))));
    }
    let (server_transport, mut peer) = InMemoryTransport::pair();
    let mut server = server(world, server_transport);
    let mut crypto = connect(&mut server, &mut peer);

    retain_ack_baselines(&mut server, [1]);
    send_sealed(&mut peer, &mut crypto, &ack(1));
    drain_payloads(&mut peer);
    server.update(2 * TICK);

    assert_eq!(server.processing_error_count(), 0);
    assert_eq!(server.counters.oversized_snapshots, 0);
    assert!(server.counters.held_back_updates > 0);
    let payloads = drain_payloads(&mut peer);
    assert_eq!(payloads.len(), 1, "the fitted snapshot was sent");
    assert!(payloads[0].len() <= MAX_IN_MEMORY_MESSAGE_BYTES);

    let emitted_tick = server.tick_id();
    let store = server.peer.session.baseline_store(SectorId::ZERO).unwrap();
    let retained = store
        .get(emitted_tick)
        .expect("the snapshot sent is retained as a baseline");
    let sent = open_delta(&mut crypto, &payloads[0]);
    assert_eq!(
        retained.entity_count(),
        entities_described(&sent).len(),
        "the retained baseline holds what was sent and nothing held back"
    );
    assert!(retained.entity_count() < FIXTURE_SYSTEMS);
}

// ── Authentication ─────────────────────────────────────────────────────

#[test]
fn a_forged_ack_cannot_move_the_session() {
    let (transport, mut peer) = InMemoryTransport::pair();
    let mut server = server(World::new(), transport);
    connect(&mut server, &mut peer);
    retain_ack_baselines(&mut server, [1, 2, 3]);

    // The attacker knows the tick — it is in every snapshot in cleartext —
    // but not the session key.
    let mut forged = SessionCrypto::from_token(&ResumeToken::from_bytes([0xFF; 32]));
    send_sealed(&mut peer, &mut forged, &ack(3));
    // ...and a bare, unauthenticated ack, which is what the old protocol
    // accepted.
    peer.send_unreliable(Message::unreliable(ack(3))).unwrap();
    server.update(2 * TICK);

    assert_eq!(server.peer.session.last_acked_tick(SectorId::ZERO), None);
    assert_eq!(server.auth_failure_count(), 1);
    assert_eq!(server.processing_error_count(), 1);
}

#[test]
fn a_genuine_ack_is_accepted_and_its_replay_is_not() {
    let (transport, mut peer) = InMemoryTransport::pair();
    let mut server = server(World::new(), transport);
    let mut crypto = connect(&mut server, &mut peer);
    retain_ack_baselines(&mut server, [1, 2]);

    let sealed = crypto.seal(&ack(1)).expect("counter space available");
    peer.send_unreliable(Message::unreliable(sealed.clone()))
        .unwrap();
    server.update(2 * TICK);
    assert_eq!(
        server.peer.session.last_acked_tick(SectorId::ZERO),
        Some(TickId::from_raw(1))
    );
    assert_eq!(server.auth_failure_count(), 0);

    // A captured packet replayed verbatim carries a valid MAC; only the
    // replay counter rejects it.
    peer.send_unreliable(Message::unreliable(sealed)).unwrap();
    send_sealed(&mut peer, &mut crypto, &ack(2));
    server.update(3 * TICK);
    assert_eq!(
        server.peer.session.last_acked_tick(SectorId::ZERO),
        Some(TickId::from_raw(2))
    );
    assert_eq!(server.auth_failure_count(), 1);
}

#[test]
fn a_forged_ack_cannot_stall_keyframe_recovery() {
    let (transport, mut peer) = InMemoryTransport::pair();
    let mut server = server(world_with_one_entity(), transport);
    let mut crypto = connect(&mut server, &mut peer);

    // One honest ack, so the server has a baseline to delta against.
    server.update(2 * TICK);
    let msg = peer.recv().unwrap().unwrap();
    let payload = crypto.open(&msg.payload).expect("sealed snapshot");
    let tick = crcbl_net::decode_delta(payload, Trust::Authenticated)
        .expect("valid delta")
        .tick;
    send_sealed(
        &mut peer,
        &mut crypto,
        &crcbl_net::encode_ack(SectorId::ZERO, tick),
    );
    server.update(3 * TICK);

    // The client then goes quiet — which is what a desynced client looks
    // like from here. The server must stop delta-encoding against a
    // baseline the client is provably not applying.
    let mut now = 3 * TICK;
    let mut sent_keyframe = false;
    for _ in 0..(KEYFRAME_RECOVERY_SNAPSHOTS + 4) {
        now += TICK;
        server.update(now);
        for msg in drain_payloads(&mut peer) {
            let payload = crypto.open(&msg).expect("sealed snapshot");
            if crcbl_net::decode_delta(payload, Trust::Authenticated)
                .expect("valid delta")
                .is_keyframe
            {
                sent_keyframe = true;
            }
        }
    }
    assert!(
        sent_keyframe,
        "a client whose acks stop advancing must eventually be sent a keyframe"
    );
}

#[test]
fn authenticated_inputs_are_accepted_and_junk_is_counted() {
    let (transport, mut peer) = InMemoryTransport::pair();
    let mut server = server(World::new(), transport);
    let mut crypto = connect(&mut server, &mut peer);

    let input = crcbl_net::encode_client_to_server(&crcbl_net::ClientToServer::Input {
        tick: TickId::from_raw(1),
        data: vec![1, 2, 3],
    });
    send_sealed(&mut peer, &mut crypto, &input);
    send_sealed(&mut peer, &mut crypto, &[0xEE]);
    server.update(2 * TICK);

    assert_eq!(server.processing_error_count(), 1);
    assert_eq!(server.auth_failure_count(), 0);
}

// ── Inbound rate limiting ──────────────────────────────────────────────

#[test]
fn inbound_message_limit_accepts_boundary_then_drops_next() {
    let (transport, mut peer) = InMemoryTransport::pair();
    let mut server = server(World::new(), transport);
    let mut crypto = connect(&mut server, &mut peer);
    server.set_inbound_rate_limit_config(InboundRateLimitConfig {
        messages_per_second: 2,
        bytes_per_second: 1_024,
    });
    retain_ack_baselines(&mut server, 1..=3);
    for tick in 1..=3 {
        send_sealed(&mut peer, &mut crypto, &ack(tick));
    }

    server.update(2 * TICK);

    assert_eq!(
        server.peer.session.last_acked_tick(SectorId::ZERO),
        Some(TickId::from_raw(2))
    );
    assert_eq!(server.rate_limited_message_count(), 1);
    assert_eq!(server.rate_limited_byte_count(), 0);
    assert_eq!(server.processing_error_count(), 0);
    assert!(server.is_connected());
}

#[test]
fn inbound_byte_limit_is_independent_of_message_limit() {
    let (transport, mut peer) = InMemoryTransport::pair();
    let mut server = server(World::new(), transport);
    let mut crypto = connect(&mut server, &mut peer);
    let sealed_len = (crcbl_net::auth::AUTH_OVERHEAD + ack(1).len()) as u64;
    server.set_inbound_rate_limit_config(InboundRateLimitConfig {
        messages_per_second: 2,
        bytes_per_second: sealed_len,
    });
    retain_ack_baselines(&mut server, [1, 2]);
    send_sealed(&mut peer, &mut crypto, &ack(1));
    send_sealed(&mut peer, &mut crypto, &ack(2));

    server.update(2 * TICK);

    assert_eq!(
        server.peer.session.last_acked_tick(SectorId::ZERO),
        Some(TickId::from_raw(1))
    );
    assert_eq!(server.rate_limited_message_count(), 0);
    assert_eq!(server.rate_limited_byte_count(), 1);
    assert_eq!(server.processing_error_count(), 0);
}

#[test]
fn inbound_limits_refill_only_when_injected_time_advances() {
    let (transport, mut peer) = InMemoryTransport::pair();
    let mut server = server(World::new(), transport);
    let mut crypto = connect(&mut server, &mut peer);
    server.set_inbound_rate_limit_config(InboundRateLimitConfig {
        messages_per_second: 1,
        bytes_per_second: 1_024,
    });
    retain_ack_baselines(&mut server, 1..=4);

    for tick in 1..=2 {
        send_sealed(&mut peer, &mut crypto, &ack(tick));
    }
    server.update(2 * TICK);
    assert_eq!(
        server.peer.session.last_acked_tick(SectorId::ZERO),
        Some(TickId::from_raw(1))
    );
    assert_eq!(server.rate_limited_message_count(), 1);

    // A second of injected time restores exactly one message of budget.
    send_sealed(&mut peer, &mut crypto, &ack(3));
    server.update(Duration::from_secs(1) + 2 * TICK);
    assert_eq!(
        server.peer.session.last_acked_tick(SectorId::ZERO),
        Some(TickId::from_raw(3))
    );
    assert_eq!(server.rate_limited_message_count(), 1);
    assert_eq!(server.rate_limited_byte_count(), 0);
}

#[test]
fn oversized_and_malformed_packets_are_limited_before_decode() {
    let (transport, mut peer) = InMemoryTransport::pair();
    let mut server = server(World::new(), transport);
    connect(&mut server, &mut peer);
    server.set_inbound_rate_limit_config(InboundRateLimitConfig {
        messages_per_second: 2,
        bytes_per_second: 3,
    });
    peer.send_unreliable(Message::unreliable(vec![0; 4]))
        .unwrap();
    server.update(2 * TICK);
    assert_eq!(server.rate_limited_byte_count(), 1);
    assert_eq!(server.processing_error_count(), 0);
    assert_eq!(server.auth_failure_count(), 0);
}

#[test]
fn an_unreliable_flood_cannot_head_of_line_block_the_handshake() {
    let (transport, mut peer) = InMemoryTransport::pair();
    let mut server = server(World::new(), transport);
    let budget = InboundRateLimitConfig::default().messages_per_second;
    // Twice the whole per-second budget of junk: under a single shared
    // limiter this exhausted it and the reliable queue stopped being read.
    for _ in 0..(2 * budget) {
        peer.send_unreliable(Message::unreliable(vec![0xff]))
            .unwrap();
    }
    peer.send_reliable(Message::reliable(hello(1, None)))
        .unwrap();

    server.update(Duration::ZERO);
    server.update(TICK);

    assert_eq!(server.session_state(), SessionState::Connected);
    assert!(matches!(
        crcbl_net::decode_handshake_result(&peer.recv().unwrap().unwrap().payload),
        Ok(HandshakeResult::Accept { .. })
    ));
    assert!(server.rate_limited_message_count() > 0);
}

#[test]
fn inbound_limits_are_isolated_per_server() {
    let (a_transport, mut a_peer) = InMemoryTransport::pair();
    let (b_transport, mut b_peer) = InMemoryTransport::pair();
    let mut server_a = server(World::new(), a_transport);
    let mut server_b = server(World::new(), b_transport);
    let mut crypto_a = connect(&mut server_a, &mut a_peer);
    let mut crypto_b = connect(&mut server_b, &mut b_peer);
    let limits = InboundRateLimitConfig {
        messages_per_second: 1,
        bytes_per_second: 1_024,
    };
    server_a.set_inbound_rate_limit_config(limits);
    server_b.set_inbound_rate_limit_config(limits);
    retain_ack_baselines(&mut server_a, [1]);
    retain_ack_baselines(&mut server_b, [1]);
    send_sealed(&mut a_peer, &mut crypto_a, &ack(1));
    send_sealed(&mut b_peer, &mut crypto_b, &ack(1));

    server_a.update(2 * TICK);
    server_b.update(2 * TICK);

    assert_eq!(
        server_a.peer.session.last_acked_tick(SectorId::ZERO),
        Some(TickId::from_raw(1))
    );
    assert_eq!(
        server_b.peer.session.last_acked_tick(SectorId::ZERO),
        Some(TickId::from_raw(1))
    );
    assert_eq!(server_a.rate_limited_message_count(), 0);
    assert_eq!(server_b.rate_limited_message_count(), 0);
}

// ── Debug ──────────────────────────────────────────────────────────────

#[test]
fn the_servers_debug_output_names_it_and_reports_whether_it_is_connected() {
    let (transport, _peer) = InMemoryTransport::pair();
    let server = server(World::new(), transport);
    let s = format!("{server:?}");
    assert!(s.contains("Server"));
    assert!(s.contains("connected"));
}
