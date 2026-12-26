//! The client's own tests: handshake, snapshots, console sets, edits, and interpolation.

use super::*;
use crcbl_net::auth::AUTH_TAG;
use crcbl_net::{Delta, InMemoryTransport, RejectReason};

// ── Helpers ────────────────────────────────────────────────────────────

pub(super) const COMPATIBILITY: ProtocolCompatibility = ProtocolCompatibility {
    protocol_version: ProtocolCompatibility::DEFAULT.protocol_version,
    engine_build_id: 0x0043_5243_424C,
    schema_hash: 0x0053_5256,
};

pub(super) const TICK: Duration = Duration::from_nanos(16_666_667);

pub(super) fn client(transport: InMemoryTransport) -> Client<InMemoryTransport> {
    Client::new_with_compatibility(
        World::new(),
        transport,
        60,
        COMPATIBILITY,
        PlayerId::from_seed(112),
    )
}

/// Play the server side of a handshake and return the channel the peer
/// must seal its snapshots with.
pub(super) fn connect(
    client: &mut Client<InMemoryTransport>,
    peer: &mut InMemoryTransport,
    now: Duration,
) -> SessionCrypto {
    accept_hello(client, peer, now, ResumeToken::from_bytes([0xA5; 32]))
}

fn accept_hello(
    client: &mut Client<InMemoryTransport>,
    peer: &mut InMemoryTransport,
    now: Duration,
    token: ResumeToken,
) -> SessionCrypto {
    client.update(now);
    let hello =
        crcbl_net::decode_hello(&peer.recv().unwrap().expect("client sends a hello").payload)
            .expect("client hello decodes");
    peer.send_reliable(Message::reliable(crcbl_net::encode_handshake_result(
        &HandshakeResult::Accept {
            generation: hello.generation,
            session_id: SessionId(1),
            resume_token: token,
            server_tick: TickId::ZERO,
        },
    )))
    .unwrap();
    client.update(now);
    assert_eq!(client.session_id(), Some(SessionId(1)));
    SessionCrypto::from_token(&token)
}

pub(super) fn send_sealed(
    peer: &mut InMemoryTransport,
    crypto: &mut SessionCrypto,
    payload: &[u8],
) {
    let sealed = crypto.seal(payload).expect("counter space available");
    peer.send_unreliable(Message::unreliable(sealed)).unwrap();
}

/// Open the next message from the client and decode it as an ack.
fn expect_ack(peer: &mut InMemoryTransport, crypto: &mut SessionCrypto) -> crcbl_net::Ack {
    let msg = peer.recv().unwrap().expect("client sends a message");
    assert_eq!(msg.payload.first(), Some(&AUTH_TAG));
    let payload = crypto.open(&msg.payload).expect("client seals its acks");
    crcbl_net::decode_ack(payload).expect("payload is an ack")
}

/// Build a keyframe delta payload for `sector` at `tick`.
pub(super) fn keyframe_snapshot_for_sector(
    sector: SectorId,
    tick: u64,
    system_data: &[(u32, Vec<u8>)],
) -> Vec<u8> {
    let snapshots: Vec<_> = system_data
        .iter()
        .map(|&(system_id, ref data)| crcbl_net::SystemSnapshot {
            system_id,
            data: entity_blob_of(data),
        })
        .collect();
    let delta = DeltaCodec::encode_with_sector(sector, TickId::from_raw(tick), &snapshots, None)
        .expect("valid snapshot");
    crcbl_net::encode_delta(&delta).expect("valid delta")
}

/// Wrap raw component bytes as a single-entity blob unless they already
/// are one.
fn entity_blob_of(data: &[u8]) -> Vec<u8> {
    let mut cursor = 0usize;
    let is_entity_blob = loop {
        if cursor == data.len() {
            break true;
        }
        if data.len() - cursor < 12 {
            break false;
        }
        let len = u32::from_le_bytes(data[cursor + 8..cursor + 12].try_into().unwrap()) as usize;
        cursor += 12;
        if len > data.len() - cursor {
            break false;
        }
        cursor += len;
    };
    if is_entity_blob {
        return data.to_vec();
    }
    let mut blob = Vec::new();
    crcbl_net::encode_entity_entry(&mut blob, 0, data);
    blob
}

pub(super) fn keyframe_snapshot(tick: u64, system_data: &[(u32, Vec<u8>)]) -> Vec<u8> {
    keyframe_snapshot_for_sector(SectorId::ZERO, tick, system_data)
}

fn delta_payload(delta: Delta) -> Vec<u8> {
    crcbl_net::encode_delta(&delta).expect("valid delta")
}

/// The replicated id transforms travel under.
pub(super) fn physics() -> u32 {
    replicated_system_id(PhysicsSystem::NAME)
}

/// Transforms at `x` along the X axis, in the quantized wire form.
pub(super) fn transform_blob(entities: &[(u64, f64)]) -> Vec<u8> {
    let mut blob = Vec::new();
    for &(bits, x) in entities {
        let mut data = Vec::new();
        Transform::from_position(glam::DVec3::new(x, 0.0, 0.0)).encode_wire(&mut data);
        crcbl_net::encode_entity_entry(&mut blob, bits, &data);
    }
    blob
}

// ── Construction ───────────────────────────────────────────────────────

#[test]
#[should_panic(expected = "engine_build_id and schema_hash must be non-zero")]
fn placeholder_compatibility_is_refused() {
    let (transport, _peer) = InMemoryTransport::pair();
    let _ = Client::new_with_compatibility(
        World::new(),
        transport,
        60,
        ProtocolCompatibility::DEFAULT,
        PlayerId::from_seed(113),
    );
}

#[test]
fn client_creates_with_empty_buffers() {
    let (transport, _peer) = InMemoryTransport::pair();
    let client = client(transport);
    assert!(client.is_connected());
    let debug = format!("{client:?}");
    assert!(debug.contains("prev_snapshot_tick: None"));
    assert!(debug.contains("current_snapshot_tick: None"));
}

// ── Authentication ─────────────────────────────────────────────────────

#[test]
fn an_unauthenticated_snapshot_is_never_applied() {
    let (client_transport, mut peer) = InMemoryTransport::pair();
    let mut client = client(client_transport);
    connect(&mut client, &mut peer, Duration::ZERO);

    // Bare, exactly as the old protocol sent it.
    peer.send_unreliable(Message::unreliable(keyframe_snapshot(1, &[])))
        .unwrap();
    // Sealed under a key that is not this session's.
    let mut forged = SessionCrypto::from_token(&ResumeToken::from_bytes([0x11; 32]));
    send_sealed(&mut peer, &mut forged, &keyframe_snapshot(1, &[]));
    client.update(TICK);

    assert_eq!(client.last_applied_tick(), TickId::ZERO);
    assert_eq!(client.auth_failure_count(), 1);
    assert_eq!(client.processing_error_count(), 1);
}

#[test]
fn a_replayed_snapshot_is_rejected() {
    let (client_transport, mut peer) = InMemoryTransport::pair();
    let mut client = client(client_transport);
    let mut crypto = connect(&mut client, &mut peer, Duration::ZERO);

    let sealed = crypto
        .seal(&keyframe_snapshot(1, &[]))
        .expect("counter space available");
    peer.send_unreliable(Message::unreliable(sealed.clone()))
        .unwrap();
    client.update(TICK);
    assert_eq!(client.last_applied_tick(), TickId::from_raw(1));
    assert_eq!(client.auth_failure_count(), 0);

    peer.send_unreliable(Message::unreliable(sealed)).unwrap();
    client.update(2 * TICK);
    assert_eq!(client.auth_failure_count(), 1);
}

// ── Session end ────────────────────────────────────────────────────────

fn send_session_end(
    peer: &mut InMemoryTransport,
    crypto: &mut SessionCrypto,
    reason: SessionEndReason,
) {
    let sealed = crypto
        .seal(&crcbl_net::encode_session_ended(reason))
        .expect("counter space available");
    peer.send_reliable(Message::reliable(sealed)).unwrap();
}

#[test]
fn a_sealed_session_end_ends_the_session_and_the_handshaking() {
    let (client_transport, mut peer) = InMemoryTransport::pair();
    let mut client = client(client_transport);
    let mut crypto = connect(&mut client, &mut peer, Duration::ZERO);

    send_session_end(&mut peer, &mut crypto, SessionEndReason::KICKED);
    client.update(TICK);
    assert_eq!(
        client.ended(),
        Some(Ended::ByServer(SessionEndReason::KICKED)),
        "told, and the link still up"
    );
    assert_eq!(client.session_id(), None);
    assert_eq!(client.processing_error_count(), 0);

    // Well past every handshake timeout and backoff: nothing is sent,
    // neither a hello nor anything sealed under the ended key.
    client.set_input(vec![1]);
    client.update(Duration::from_secs(60));
    assert!(peer.recv().unwrap().is_none());
}

#[test]
fn a_forged_session_end_is_an_auth_failure_and_ends_nothing() {
    let (client_transport, mut peer) = InMemoryTransport::pair();
    let mut client = client(client_transport);
    connect(&mut client, &mut peer, Duration::ZERO);

    let mut forged = SessionCrypto::from_token(&ResumeToken::from_bytes([0x11; 32]));
    send_session_end(&mut peer, &mut forged, SessionEndReason::HOST_LEFT);
    client.update(TICK);

    assert_eq!(client.ended(), None);
    assert_eq!(client.auth_failure_count(), 1);
    assert_eq!(client.session_id(), Some(SessionId(1)));
}

#[test]
fn what_the_server_sent_before_ending_is_dropped_without_an_error() {
    let (client_transport, mut peer) = InMemoryTransport::pair();
    let mut client = client(client_transport);
    let mut crypto = connect(&mut client, &mut peer, Duration::ZERO);

    send_sealed(&mut peer, &mut crypto, &keyframe_snapshot(1, &[]));
    send_session_end(&mut peer, &mut crypto, SessionEndReason::HOST_LEFT);
    client.update(TICK);

    assert_eq!(
        client.ended(),
        Some(Ended::ByServer(SessionEndReason::HOST_LEFT))
    );
    assert_eq!(client.last_applied_tick(), TickId::ZERO);
    assert_eq!(client.auth_failure_count(), 0);
    assert_eq!(client.processing_error_count(), 0);
}

/// **The tick lead is the newest tick stamped on an input less the newest
/// snapshot's**: none before a snapshot. Accepted at tick zero with no
/// round trip, the input clock runs half a tick of margin ahead of the
/// server time, so ten ticks on it has reached tick 10; a snapshot of
/// tick 4 then reads 6 — and a snapshot from further on than any tick
/// stamped
/// reads behind, negative. Neither snapshot makes the clock send a tick
/// again: the first steps it back, and the ticks it passes back over were
/// sent already.
#[test]
fn the_tick_lead_is_the_newest_tick_stamped_less_the_newest_snapshots() {
    let (client_transport, mut peer) = InMemoryTransport::pair();
    let mut client = client(client_transport);
    let mut crypto = connect(&mut client, &mut peer, Duration::ZERO);
    for tick in 1..=10 {
        client.update(TICK * tick);
    }
    assert_eq!(client.input_lead.newest_sent(), Some(TickId::from_raw(10)));
    assert_eq!(client.tick_lead(), None);

    send_sealed(&mut peer, &mut crypto, &keyframe_snapshot(4, &[]));
    client.update(TICK * 10);
    assert_eq!(client.tick_lead(), Some(10 - 4));

    send_sealed(&mut peer, &mut crypto, &keyframe_snapshot(13, &[]));
    client.update(TICK * 11);
    assert_eq!(client.tick_lead(), Some(10 - 13));
    assert_eq!(client.input_lead.newest_sent(), Some(TickId::from_raw(10)));
}

#[test]
fn a_link_that_dies_without_a_session_end_is_lost() {
    let (client_transport, mut peer) = InMemoryTransport::pair();
    let mut client = client(client_transport);
    connect(&mut client, &mut peer, Duration::ZERO);
    assert_eq!(client.ended(), None);

    drop(peer);
    client.update(TICK);
    assert_eq!(client.ended(), Some(Ended::Lost));
}

#[test]
fn reconnecting_after_an_end_joins_afresh() {
    let (client_transport, mut peer) = InMemoryTransport::pair();
    let mut client = client(client_transport);
    let mut crypto = connect(&mut client, &mut peer, Duration::ZERO);
    send_session_end(&mut peer, &mut crypto, SessionEndReason::SHUTTING_DOWN);
    client.update(TICK);

    let (client_transport, mut peer) = InMemoryTransport::pair();
    client.reconnect(client_transport);
    assert_eq!(client.ended(), None);
    client.update(2 * TICK);
    let hello = crcbl_net::decode_hello(&peer.recv().unwrap().expect("a hello").payload)
        .expect("hello decodes");
    assert_eq!(
        hello.session_token, None,
        "the ended session is not resumed"
    );
}

// ── Events ─────────────────────────────────────────────────────────────

fn send_event(peer: &mut InMemoryTransport, crypto: &mut SessionCrypto, data: &[u8]) {
    let event = crcbl_net::encode_server_to_client(&crcbl_net::ServerToClient::Event {
        data: data.to_vec(),
    });
    let sealed = crypto.seal(&event).expect("counter space available");
    peer.send_reliable(Message::reliable(sealed)).unwrap();
}

#[test]
fn a_sealed_event_is_taken_once_and_in_the_order_sent() {
    let (client_transport, mut peer) = InMemoryTransport::pair();
    let mut client = client(client_transport);
    let mut crypto = connect(&mut client, &mut peer, Duration::ZERO);

    send_event(&mut peer, &mut crypto, b"first");
    send_event(&mut peer, &mut crypto, b"second");
    client.update(TICK);
    assert_eq!(
        client.events().collect::<Vec<_>>(),
        vec![b"first".to_vec(), b"second".to_vec()]
    );
    assert_eq!(client.events().count(), 0, "taken once");
    assert_eq!(client.ended(), None, "an event is not a session end");
    assert_eq!(client.processing_error_count(), 0);
}

#[test]
fn a_forged_or_malformed_event_is_not_handed_to_the_game() {
    let (client_transport, mut peer) = InMemoryTransport::pair();
    let mut client = client(client_transport);
    let mut crypto = connect(&mut client, &mut peer, Duration::ZERO);

    let mut forged = SessionCrypto::from_token(&ResumeToken::from_bytes([0x11; 32]));
    send_event(&mut peer, &mut forged, b"forged");
    client.update(TICK);
    assert_eq!(client.auth_failure_count(), 1);

    // Sealed under the right key, but a length past the bytes it carries.
    let mut truncated = crcbl_net::encode_server_to_client(&crcbl_net::ServerToClient::Event {
        data: b"whole".to_vec(),
    });
    truncated.pop();
    let sealed = crypto.seal(&truncated).expect("counter space available");
    peer.send_reliable(Message::reliable(sealed)).unwrap();
    client.update(2 * TICK);
    assert_eq!(client.processing_error_count(), 1);
    assert_eq!(client.events().count(), 0);
}

#[test]
fn events_past_the_cap_are_dropped_and_counted() {
    let (client_transport, mut peer) = InMemoryTransport::pair();
    let mut client = client(client_transport);
    let mut crypto = connect(&mut client, &mut peer, Duration::ZERO);

    for index in 0..=MAX_QUEUED_EVENTS {
        send_event(&mut peer, &mut crypto, &index.to_le_bytes());
    }
    client.update(TICK);
    let taken: Vec<_> = client.events().collect();
    assert_eq!(taken.len(), MAX_QUEUED_EVENTS);
    assert_eq!(
        taken.last(),
        Some(&(MAX_QUEUED_EVENTS - 1).to_le_bytes().to_vec()),
        "the newest is the one dropped"
    );
    assert_eq!(client.dropped_event_count(), 1);
}

// ── Console sets ───────────────────────────────────────────────────────

fn spin_set() -> ConsoleSet {
    ConsoleSet {
        name: "sv_spin_rate".to_owned(),
        value: "2".to_owned(),
    }
}

#[test]
fn a_console_set_before_the_session_is_refused_and_nothing_is_sent() {
    let (client_transport, mut peer) = InMemoryTransport::pair();
    let mut client = client(client_transport);
    assert!(matches!(
        client.send_console_set(&spin_set()),
        Err(ConsoleSetNotSent::NotInSession)
    ));
    assert!(peer.recv_reliable().unwrap().is_none(), "nothing went out");
}

#[test]
fn a_console_set_goes_sealed_on_the_reliable_channel_as_a_command() {
    let (client_transport, mut peer) = InMemoryTransport::pair();
    let mut client = client(client_transport);
    let mut crypto = connect(&mut client, &mut peer, Duration::ZERO);
    client.send_console_set(&spin_set()).expect("in session");
    let msg = peer.recv_reliable().unwrap().expect("the set went out");
    assert_eq!(msg.kind, MessageKind::Reliable);
    let opened = crypto
        .open(&msg.payload)
        .expect("sealed with the session key");
    let crcbl_net::ClientToServer::Command { data } =
        crcbl_net::decode_client_to_server(opened).expect("a command")
    else {
        panic!("a console set travels as a command");
    };
    assert_eq!(
        crcbl_net::decode_console_set(&data).expect("a set"),
        spin_set()
    );
}

#[test]
fn a_sealed_console_reply_is_taken_once_and_not_handed_to_the_game() {
    let (client_transport, mut peer) = InMemoryTransport::pair();
    let mut client = client(client_transport);
    let mut crypto = connect(&mut client, &mut peer, Duration::ZERO);
    let reply = ConsoleReply {
        name: "sv_spin_rate".to_owned(),
        value: "2".to_owned(),
        outcome: crcbl_net::ConsoleOutcome::Applied(TickId::from_raw(9)),
    };
    let sealed = crypto
        .seal(&crcbl_net::encode_console_reply(&reply).expect("short enough"))
        .expect("counter space available");
    peer.send_reliable(Message::reliable(sealed)).unwrap();
    client.update(TICK);
    assert_eq!(client.console_replies().collect::<Vec<_>>(), [reply]);
    assert_eq!(client.console_replies().count(), 0, "taken once");
    assert_eq!(client.events().count(), 0, "a reply is no game event");
    assert_eq!(client.ended(), None, "nor a session end");
    assert_eq!(client.processing_error_count(), 0);
}

// ── Scene edits ────────────────────────────────────────────────────────

#[test]
fn an_edit_before_the_session_is_refused_and_spends_no_id() {
    let (client_transport, mut peer) = InMemoryTransport::pair();
    let mut client = client(client_transport);
    assert!(matches!(
        client.send_edit(vec![1, 1]),
        Err(EditNotSent::NotInSession)
    ));
    assert!(peer.recv_reliable().unwrap().is_none(), "nothing went out");
    let mut crypto = connect(&mut client, &mut peer, Duration::ZERO);
    assert_eq!(client.send_edit(vec![1, 1]).expect("in session"), 1);
    let msg = peer.recv_reliable().unwrap().expect("the edit went out");
    let _ = crypto
        .open(&msg.payload)
        .expect("sealed with the session key");
}

#[test]
fn an_edit_goes_sealed_on_the_reliable_channel_as_a_numbered_command() {
    let (client_transport, mut peer) = InMemoryTransport::pair();
    let mut client = client(client_transport);
    let mut crypto = connect(&mut client, &mut peer, Duration::ZERO);
    let drag = EditGesture { id: 4, last: true };
    for (op, gesture, expected_id) in [
        (vec![1, 1], None, 1),
        (vec![1, 2], Some(drag), 2),
        (vec![1, 3], None, 3),
    ] {
        let id = match gesture {
            None => client.send_edit(op.clone()),
            Some(gesture) => client.send_edit_in(op.clone(), gesture),
        }
        .expect("in session");
        assert_eq!(id, expected_id, "each request numbered in turn");
        let msg = peer.recv_reliable().unwrap().expect("the edit went out");
        assert_eq!(msg.kind, MessageKind::Reliable);
        let opened = crypto
            .open(&msg.payload)
            .expect("sealed with the session key");
        let crcbl_net::ClientToServer::Command { data } =
            crcbl_net::decode_client_to_server(opened).expect("a command")
        else {
            panic!("an edit travels as a command");
        };
        assert_eq!(
            crcbl_net::decode_edit_request(&data).expect("an edit"),
            EditRequest {
                request_id: id,
                gesture,
                op
            }
        );
    }
    let too_long = vec![0; crcbl_net::MAX_EDIT_OP_BYTES + 1];
    assert!(matches!(
        client.send_edit(too_long),
        Err(EditNotSent::TooLong(_))
    ));
}

#[test]
fn sealed_edit_replies_and_notices_are_taken_once_and_not_handed_to_the_game() {
    let (client_transport, mut peer) = InMemoryTransport::pair();
    let mut client = client(client_transport);
    let mut crypto = connect(&mut client, &mut peer, Duration::ZERO);
    let reply = EditReply {
        request_id: 3,
        outcome: crcbl_net::EditOutcome::Applied { revision: 5 },
    };
    let notice = EditNotice {
        revision: 5,
        author: 2,
        gesture: Some(9),
        op: vec![1, 1],
    };
    for payload in [
        crcbl_net::encode_edit_notice(&notice).expect("short enough"),
        crcbl_net::encode_edit_reply(&reply).expect("short enough"),
    ] {
        let sealed = crypto.seal(&payload).expect("counter space available");
        peer.send_reliable(Message::reliable(sealed)).unwrap();
    }
    client.update(TICK);
    assert_eq!(client.edit_replies().collect::<Vec<_>>(), [reply]);
    assert_eq!(client.edit_replies().count(), 0, "taken once");
    assert_eq!(client.edit_notices().collect::<Vec<_>>(), [notice]);
    assert_eq!(client.edit_notices().count(), 0, "taken once");
    assert_eq!(client.events().count(), 0, "neither is a game event");
    assert_eq!(client.console_replies().count(), 0);
    assert_eq!(client.ended(), None, "nor a session end");
    assert_eq!(client.processing_error_count(), 0);
}

#[test]
fn edit_notices_past_the_cap_are_dropped_and_counted() {
    let (client_transport, mut peer) = InMemoryTransport::pair();
    let mut client = client(client_transport);
    let mut crypto = connect(&mut client, &mut peer, Duration::ZERO);
    for revision in 0..=MAX_QUEUED_EVENTS as u64 {
        let notice = EditNotice {
            revision,
            author: 1,
            gesture: None,
            op: Vec::new(),
        };
        let payload = crcbl_net::encode_edit_notice(&notice).expect("short enough");
        let sealed = crypto.seal(&payload).expect("counter space available");
        peer.send_reliable(Message::reliable(sealed)).unwrap();
    }
    client.update(TICK);
    let taken: Vec<u64> = client
        .edit_notices()
        .map(|notice| notice.revision)
        .collect();
    assert_eq!(taken, (0..MAX_QUEUED_EVENTS as u64).collect::<Vec<_>>());
    assert_eq!(client.dropped_event_count(), 1, "the newest one");
}

// ── Handshake recovery ─────────────────────────────────────────────────

#[test]
fn a_forged_transient_reject_does_not_wedge_the_client() {
    let (client_transport, mut peer) = InMemoryTransport::pair();
    let mut client = client(client_transport);

    client.update(Duration::ZERO);
    let generation = crcbl_net::decode_hello(&peer.recv().unwrap().unwrap().payload)
        .unwrap()
        .generation;
    // The handshake carries no MAC, so anyone who saw the hello can forge
    // this. It must cost a retry delay, not the session.
    peer.send_reliable(Message::reliable(crcbl_net::encode_handshake_result(
        &HandshakeResult::Reject {
            generation,
            reason: RejectReason {
                code: RejectReason::SERVER_FULL,
                msg: "full".into(),
            },
        },
    )))
    .unwrap();
    client.update(TICK);
    assert!(!client.handshake_blocked());
    assert_eq!(
        client.handshake_refusal(),
        None,
        "a transient one is no refusal"
    );
    // Backoff holds the retry briefly...
    client.update(2 * TICK);
    assert!(peer.recv().unwrap().is_none());

    // ...and then the client tries again on its own.
    client.update(Duration::from_secs(1));
    let retry = crcbl_net::decode_hello(
        &peer
            .recv()
            .unwrap()
            .expect("client retries after a transient rejection")
            .payload,
    )
    .unwrap();
    assert!(retry.generation > generation);
}

#[test]
fn two_invalid_session_token_rejects_drop_the_stale_resume_token() {
    let (client_transport, mut peer) = InMemoryTransport::pair();
    let mut client = client(client_transport);
    let initial_token = ResumeToken::from_bytes([0xA5; 32]);
    accept_hello(&mut client, &mut peer, Duration::ZERO, initial_token);

    // A server restart leaves the client holding a resume token the
    // server no longer recognises; every token-bearing hello is rejected
    // as INVALID_SESSION_TOKEN.
    let (client_transport, mut peer) = InMemoryTransport::pair();
    client.reconnect(client_transport);
    client.update(TICK);
    let first = crcbl_net::decode_hello(&peer.recv().unwrap().unwrap().payload)
        .expect("client sends a resume hello");
    let first_generation = first.generation;
    assert_eq!(first.session_token, Some(initial_token));

    let reject = |peer: &mut InMemoryTransport, generation: u64| {
        peer.send_reliable(Message::reliable(crcbl_net::encode_handshake_result(
            &HandshakeResult::Reject {
                generation,
                reason: RejectReason {
                    code: RejectReason::INVALID_SESSION_TOKEN,
                    msg: "fresh handshake must not include a session token".into(),
                },
            },
        )))
        .unwrap();
    };
    reject(&mut peer, first_generation);
    client.update(Duration::from_secs(1));
    // One rejection must not throw the still-valid credential away: the
    // next hello, sent once the backoff elapses, still carries the token.
    client.update(Duration::from_secs(2));
    let second = crcbl_net::decode_hello(&peer.recv().unwrap().unwrap().payload)
        .expect("client retries after a token rejection");
    assert_eq!(second.session_token, Some(initial_token));
    reject(&mut peer, second.generation);
    client.update(Duration::from_secs(3));
    // Two consecutive rejections drop the stale token and fall back to a
    // fresh token-less join.
    client.update(Duration::from_secs(4));
    let third = crcbl_net::decode_hello(&peer.recv().unwrap().unwrap().payload)
        .expect("client falls back to a fresh join");
    assert_eq!(third.session_token, None);

    // The fresh join is accepted under a new session.
    peer.send_reliable(Message::reliable(crcbl_net::encode_handshake_result(
        &HandshakeResult::Accept {
            generation: third.generation,
            session_id: SessionId(2),
            resume_token: ResumeToken::from_bytes([0xB5; 32]),
            server_tick: TickId::ZERO,
        },
    )))
    .unwrap();
    client.update(Duration::from_secs(5));
    assert_eq!(client.session_id(), Some(SessionId(2)));
}

#[test]
fn a_permanent_reject_stops_the_client() {
    let (client_transport, mut peer) = InMemoryTransport::pair();
    let mut client = client(client_transport);

    client.update(Duration::ZERO);
    let generation = crcbl_net::decode_hello(&peer.recv().unwrap().unwrap().payload)
        .unwrap()
        .generation;
    peer.send_reliable(Message::reliable(crcbl_net::encode_handshake_result(
        &HandshakeResult::Reject {
            generation,
            reason: RejectReason {
                code: RejectReason::SCHEMA_MISMATCH,
                msg: "incompatible".into(),
            },
        },
    )))
    .unwrap();
    client.update(TICK);

    assert!(client.handshake_blocked());
    assert_eq!(
        client.handshake_refusal(),
        Some(&RejectReason {
            code: RejectReason::SCHEMA_MISMATCH,
            msg: "incompatible".into(),
        }),
        "the client forgot why it was refused"
    );
    client.update(Duration::from_secs(60));
    assert!(
        peer.recv().unwrap().is_none(),
        "a schema mismatch cannot be resolved by retrying"
    );
    assert_eq!(client.session_id(), None);
}

#[test]
fn an_unanswered_hello_times_out_and_is_retried() {
    let (client_transport, mut peer) = InMemoryTransport::pair();
    let mut client = client(client_transport);

    client.update(Duration::ZERO);
    let first = crcbl_net::decode_hello(&peer.recv().unwrap().unwrap().payload)
        .unwrap()
        .generation;
    client.update(TICK);
    assert!(peer.recv().unwrap().is_none(), "no reply yet, no retry yet");

    client.update(HANDSHAKE_TIMEOUT + Duration::from_secs(10));
    let second = crcbl_net::decode_hello(
        &peer
            .recv()
            .unwrap()
            .expect("a lost hello is eventually resent")
            .payload,
    )
    .unwrap()
    .generation;
    assert!(second > first);
}

#[test]
fn rejects_stale_and_unsolicited_handshake_replies() {
    let (client_transport, mut peer) = InMemoryTransport::pair();
    let mut client = client(client_transport);
    let initial_token = ResumeToken::from_bytes([1; 32]);
    accept_hello(&mut client, &mut peer, Duration::ZERO, initial_token);
    let stale_generation = client.handshake_generation;

    let (client_transport, mut peer) = InMemoryTransport::pair();
    client.reconnect(client_transport);
    client.update(TICK);
    let reconnect_generation = crcbl_net::decode_hello(&peer.recv().unwrap().unwrap().payload)
        .unwrap()
        .generation;
    assert!(reconnect_generation > stale_generation);

    // A reply carrying the previous generation must not replace the
    // credential the client is still waiting to renew.
    peer.send_reliable(Message::reliable(crcbl_net::encode_handshake_result(
        &HandshakeResult::Accept {
            generation: stale_generation,
            session_id: SessionId(99),
            resume_token: ResumeToken::from_bytes([9; 32]),
            server_tick: TickId::ZERO,
        },
    )))
    .unwrap();
    client.update(2 * TICK);
    assert_eq!(client.session_id(), Some(SessionId(1)));
    assert_eq!(client.resume_token, Some(initial_token));
    assert_eq!(client.processing_error_count(), 1);
}

/// A forged `Accept` used to wedge the client for good.
///
/// The handshake reply is unauthenticated by design, so a peer that names
/// the outstanding generation completes it with a token of its choosing.
/// The key derived from that token opens nothing the real server sends, and
/// `handshake_complete` stopped every further hello — so the client sat
/// authenticated to nobody, counting `auth_failure_count` upwards, forever.
#[test]
fn a_session_that_never_opens_a_message_is_handshaked_again() {
    let (transport, mut peer) = InMemoryTransport::pair();
    let mut client = client(transport);

    // The forgery: a well-formed `Accept` for the outstanding generation,
    // carrying a token the server does not hold.
    let forged = ResumeToken::from_bytes([0x11; 32]);
    accept_hello(&mut client, &mut peer, Duration::ZERO, forged);
    assert!(client.handshake_complete, "the client took the accept");

    // The real server's snapshots now fail their MAC, which is all the
    // client can see: it cannot tell a forged accept from a corrupt packet.
    let mut real = SessionCrypto::from_token(&ResumeToken::from_bytes([0xA5; 32]));
    send_sealed(&mut peer, &mut real, &keyframe_snapshot(1, &[(1, vec![7])]));
    client.update(TICK);
    assert_eq!(client.auth_failure_count(), 1, "the snapshot did not open");
    assert!(peer.recv().unwrap().is_none(), "and nothing is sent back");

    // Past the proof timeout the session is abandoned, and the hello that
    // replaces it waits out the ordinary retry backoff.
    client.update(SESSION_PROOF_TIMEOUT);
    assert!(!client.handshake_complete, "an unproven session is dropped");
    client.update(SESSION_PROOF_TIMEOUT + HANDSHAKE_RETRY_BASE);
    let hello = peer.recv().unwrap().expect("the client handshakes again");
    crcbl_net::decode_hello(&hello.payload).expect("it is a hello");
}

/// One quiet session costs the resume token nothing; two cost it the token.
///
/// The same two-strike rule the `INVALID_SESSION_TOKEN` rejection uses, and
/// for the same reason — a server that merely fell silent must not force a
/// fresh join, but a token that has now failed twice is not worth resending.
#[test]
fn two_unproven_sessions_drop_the_resume_token() {
    let (transport, mut peer) = InMemoryTransport::pair();
    let mut client = client(transport);

    let token = ResumeToken::from_bytes([0x11; 32]);
    accept_hello(&mut client, &mut peer, Duration::ZERO, token);

    // One quiet session: expire it, then let the backoff run out.
    client.update(SESSION_PROOF_TIMEOUT);
    let second_at = SESSION_PROOF_TIMEOUT + HANDSHAKE_RETRY_BASE;
    client.update(second_at);
    let hello = peer.recv().unwrap().expect("a second hello");
    let hello = crcbl_net::decode_hello(&hello.payload).expect("it is a hello");
    assert_eq!(
        hello.session_token,
        Some(token),
        "one quiet session keeps the credential, so the hello resumes"
    );

    // Answer it the same way and let that session go quiet too.
    peer.send_reliable(Message::reliable(crcbl_net::encode_handshake_result(
        &HandshakeResult::Accept {
            generation: hello.generation,
            session_id: SessionId(1),
            resume_token: token,
            server_tick: TickId::ZERO,
        },
    )))
    .unwrap();
    client.update(second_at);
    client.update(second_at + SESSION_PROOF_TIMEOUT);
    client.update(second_at + SESSION_PROOF_TIMEOUT + 2 * HANDSHAKE_RETRY_BASE);
    let hello = peer.recv().unwrap().expect("a third hello");
    let hello = crcbl_net::decode_hello(&hello.payload).expect("it is a hello");
    assert_eq!(
        hello.session_token, None,
        "the second unproven session drops the token, so this is a fresh join"
    );
}

#[test]
#[should_panic(expected = "handshake generation exhausted; recreate the client")]
fn handshake_generation_never_wraps() {
    let (transport, _peer) = InMemoryTransport::pair();
    let mut client = client(transport);
    client.handshake_generation = u64::MAX;
    client.send_hello();
}

// ── Input send ─────────────────────────────────────────────────────────

#[test]
fn set_input_sends_sealed_input_on_each_tick() {
    let (client_transport, mut peer) = InMemoryTransport::pair();
    let mut client = client(client_transport);
    let mut crypto = connect(&mut client, &mut peer, Duration::ZERO);
    client.set_input(vec![1, 2, 3]);

    client.update(2 * TICK);

    let msg = peer.recv().unwrap().expect("input is sent");
    assert_eq!(msg.kind, MessageKind::Unreliable);
    let payload = crypto.open(&msg.payload).expect("input is sealed");
    assert!(crcbl_net::decode_client_to_server(payload).is_ok());
}

#[test]
fn no_input_sends_nothing_but_the_hello() {
    let (client_transport, mut peer) = InMemoryTransport::pair();
    let mut client = client(client_transport);

    client.update(Duration::ZERO);
    client.update(TICK);

    let hello = peer.recv().unwrap().unwrap();
    assert!(crcbl_net::decode_hello(&hello.payload).is_ok());
    assert!(peer.recv().unwrap().is_none());
}

// ── Snapshot receive ───────────────────────────────────────────────────

#[test]
fn applies_a_keyframe_and_acks_it() {
    let (client_transport, mut peer) = InMemoryTransport::pair();
    let mut client = client(client_transport);
    let mut crypto = connect(&mut client, &mut peer, Duration::ZERO);

    send_sealed(
        &mut peer,
        &mut crypto,
        &keyframe_snapshot(1, &[(0, vec![1, 0, 0, 0])]),
    );
    client.update(TICK);

    assert_eq!(client.last_applied_tick(), TickId::from_raw(1));
    assert_eq!(expect_ack(&mut peer, &mut crypto).tick, TickId::from_raw(1));
    let debug = format!("{client:?}");
    assert!(debug.contains("current_snapshot_tick: Some(TickId(1))"));
}

#[test]
fn accepts_matching_baseline_delta_and_acks_it() {
    let (client_transport, mut peer) = InMemoryTransport::pair();
    let mut client = client(client_transport);
    let mut crypto = connect(&mut client, &mut peer, Duration::ZERO);

    send_sealed(&mut peer, &mut crypto, &keyframe_snapshot(1, &[]));
    client.update(TICK);
    assert_eq!(expect_ack(&mut peer, &mut crypto).tick, TickId::from_raw(1));

    send_sealed(
        &mut peer,
        &mut crypto,
        &delta_payload(Delta {
            sector: SectorId::ZERO,
            tick: TickId::from_raw(2),
            baseline_tick: Some(TickId::from_raw(1)),
            is_keyframe: false,
            input_timing: None,
            systems: Vec::new(),
        }),
    );
    client.update(2 * TICK);

    assert_eq!(client.last_applied_tick(), TickId::from_raw(2));
    assert_eq!(expect_ack(&mut peer, &mut crypto).tick, TickId::from_raw(2));
}

#[test]
fn re_announces_its_baseline_for_any_mismatched_delta() {
    let (client_transport, mut peer) = InMemoryTransport::pair();
    let mut client = client(client_transport);
    let mut crypto = connect(&mut client, &mut peer, Duration::ZERO);

    send_sealed(&mut peer, &mut crypto, &keyframe_snapshot(5, &[]));
    client.update(TICK);
    assert_eq!(expect_ack(&mut peer, &mut crypto).tick, TickId::from_raw(5));

    // The server delta-encodes against tick 9, which this client never
    // reached. Before, the client dropped this in silence forever; the
    // baseline it does hold has to be re-announced or nothing recovers.
    send_sealed(
        &mut peer,
        &mut crypto,
        &delta_payload(Delta {
            sector: SectorId::ZERO,
            tick: TickId::from_raw(10),
            baseline_tick: Some(TickId::from_raw(9)),
            is_keyframe: false,
            input_timing: None,
            systems: Vec::new(),
        }),
    );
    client.update(2 * TICK);

    assert_eq!(client.last_applied_tick(), TickId::from_raw(5));
    assert_eq!(expect_ack(&mut peer, &mut crypto).tick, TickId::from_raw(5));

    // An older mismatched baseline re-announces too.
    send_sealed(
        &mut peer,
        &mut crypto,
        &delta_payload(Delta {
            sector: SectorId::ZERO,
            tick: TickId::from_raw(11),
            baseline_tick: Some(TickId::from_raw(4)),
            is_keyframe: false,
            input_timing: None,
            systems: Vec::new(),
        }),
    );
    client.update(3 * TICK);
    assert_eq!(expect_ack(&mut peer, &mut crypto).tick, TickId::from_raw(5));
}

#[test]
fn a_mismatched_delta_flood_produces_one_repair_ack() {
    let (client_transport, mut peer) = InMemoryTransport::pair();
    let mut client = client(client_transport);
    let mut crypto = connect(&mut client, &mut peer, Duration::ZERO);

    send_sealed(&mut peer, &mut crypto, &keyframe_snapshot(5, &[]));
    client.update(TICK);
    let _ = expect_ack(&mut peer, &mut crypto);

    for tick in 10..30 {
        send_sealed(
            &mut peer,
            &mut crypto,
            &delta_payload(Delta {
                sector: SectorId::ZERO,
                tick: TickId::from_raw(tick),
                baseline_tick: Some(TickId::from_raw(9)),
                is_keyframe: false,
                input_timing: None,
                systems: Vec::new(),
            }),
        );
    }
    client.update(2 * TICK);

    assert_eq!(expect_ack(&mut peer, &mut crypto).tick, TickId::from_raw(5));
    assert!(
        peer.recv().unwrap().is_none(),
        "20 mismatched deltas must not become 20 acks"
    );
}

#[test]
fn stale_deltas_are_ignored() {
    let (client_transport, mut peer) = InMemoryTransport::pair();
    let mut client = client(client_transport);
    let mut crypto = connect(&mut client, &mut peer, Duration::ZERO);

    send_sealed(&mut peer, &mut crypto, &keyframe_snapshot(5, &[]));
    client.update(TICK);
    let _ = expect_ack(&mut peer, &mut crypto);

    send_sealed(&mut peer, &mut crypto, &keyframe_snapshot(3, &[]));
    client.update(2 * TICK);

    assert_eq!(client.last_applied_tick(), TickId::from_raw(5));
    assert!(peer.recv().unwrap().is_none());
}

#[test]
fn reconstructs_same_tick_different_sector_values_independently() {
    let (client_transport, mut peer) = InMemoryTransport::pair();
    let mut client = client(client_transport);
    let mut crypto = connect(&mut client, &mut peer, Duration::ZERO);
    let left = SectorId { x: 1, y: 0, z: 0 };
    let right = SectorId { x: 2, y: 0, z: 0 };
    client.set_subscribed_sectors([left, right]);

    for (sector, value) in [(left, 11u32), (right, 22u32)] {
        send_sealed(
            &mut peer,
            &mut crypto,
            &keyframe_snapshot_for_sector(sector, 7, &[(42, value.to_le_bytes().to_vec())]),
        );
    }
    client.update(TICK);

    let first = expect_ack(&mut peer, &mut crypto);
    let second = expect_ack(&mut peer, &mut crypto);
    assert_eq!(first.tick, TickId::from_raw(7));
    assert_eq!(second.tick, TickId::from_raw(7));
    assert_ne!(first.sector, second.sector);
    assert_eq!(client.baseline_entity_count_in(left), 1);
    assert_eq!(client.baseline_entity_count_in(right), 1);
    assert_ne!(
        client.baseline_state_hash_in(left),
        client.baseline_state_hash_in(right),
        "same tick and system id with distinct values must retain independent baselines"
    );
}

#[test]
fn unknown_sectors_do_not_allocate_replication_state() {
    let (client_transport, mut peer) = InMemoryTransport::pair();
    let mut client = client(client_transport);
    let mut crypto = connect(&mut client, &mut peer, Duration::ZERO);

    for x in 1..=100 {
        send_sealed(
            &mut peer,
            &mut crypto,
            &keyframe_snapshot_for_sector(SectorId { x, y: 0, z: 0 }, 1, &[]),
        );
    }
    client.update(TICK);

    assert!(client.baselines.is_empty());
    assert!(client.frames.is_empty());
    assert_eq!(client.processing_error_count(), 100);
    assert!(peer.recv().unwrap().is_none());
}

#[test]
fn changing_subscriptions_drops_inactive_sector_state() {
    let (client_transport, mut peer) = InMemoryTransport::pair();
    let mut client = client(client_transport);
    let mut crypto = connect(&mut client, &mut peer, Duration::ZERO);
    let sector = SectorId { x: 1, y: 0, z: 0 };
    client.set_subscribed_sectors([sector]);
    send_sealed(
        &mut peer,
        &mut crypto,
        &keyframe_snapshot_for_sector(sector, 1, &[]),
    );
    client.update(TICK);
    assert!(client.baselines.contains_key(&sector));

    client.set_subscribed_sectors([]);
    assert!(client.baselines.is_empty());
    assert!(client.frames.is_empty());
}

#[test]
fn an_unbounded_snapshot_flood_is_budgeted() {
    let (client_transport, mut peer) = InMemoryTransport::pair();
    let mut client = client(client_transport);
    let mut crypto = connect(&mut client, &mut peer, Duration::ZERO);
    client.set_inbound_rate_limit_config(InboundRateLimitConfig {
        messages_per_second: 4,
        bytes_per_second: 1_024 * 1_024,
    });

    for tick in 1..=32 {
        send_sealed(&mut peer, &mut crypto, &keyframe_snapshot(tick, &[]));
    }
    client.update(TICK);

    assert_eq!(
        client.last_applied_tick(),
        TickId::from_raw(4),
        "the client must stop draining when its budget is spent"
    );
    assert_eq!(client.rate_limited_message_count(), 1);
}

// ── Interpolation buffer ───────────────────────────────────────────────

#[test]
fn newer_snapshot_slides_buffer_and_older_does_not() {
    let (client_transport, mut peer) = InMemoryTransport::pair();
    let mut client = client(client_transport);
    let mut crypto = connect(&mut client, &mut peer, Duration::ZERO);

    send_sealed(
        &mut peer,
        &mut crypto,
        &keyframe_snapshot(1, &[(0, vec![1, 0, 0, 0])]),
    );
    client.update(TICK);
    let debug = format!("{client:?}");
    assert!(debug.contains("current_snapshot_tick: Some(TickId(1))"));
    assert!(debug.contains("prev_snapshot_tick: None"));

    send_sealed(
        &mut peer,
        &mut crypto,
        &keyframe_snapshot(2, &[(0, vec![2, 0, 0, 0])]),
    );
    client.update(2 * TICK);
    let debug = format!("{client:?}");
    assert!(debug.contains("current_snapshot_tick: Some(TickId(2))"));
    assert!(debug.contains("prev_snapshot_tick: Some(TickId(1))"));

    send_sealed(
        &mut peer,
        &mut crypto,
        &keyframe_snapshot(1, &[(0, vec![9, 0, 0, 0])]),
    );
    client.update(3 * TICK);
    let debug = format!("{client:?}");
    assert!(debug.contains("current_snapshot_tick: Some(TickId(2))"));
}

#[test]
fn baseline_entity_count_tracks_applied_snapshot() {
    let (client_transport, mut peer) = InMemoryTransport::pair();
    let mut client = client(client_transport);
    let mut crypto = connect(&mut client, &mut peer, Duration::ZERO);

    let mut data = Vec::new();
    for i in 0u64..3 {
        crcbl_net::encode_entity_entry(&mut data, i, &((i * 10) as u32).to_le_bytes());
    }
    send_sealed(&mut peer, &mut crypto, &keyframe_snapshot(5, &[(1, data)]));
    client.update(TICK);

    assert_eq!(client.baseline_entity_count(), 3);
    assert_eq!(client.baseline_system_count(), 1);
}

// ── Interpolation alpha ────────────────────────────────────────────────

#[test]
fn alpha_falls_back_to_the_local_clock_without_two_snapshots() {
    let (transport, _peer) = InMemoryTransport::pair();
    let mut client = client(transport);

    assert!((client.update(TICK) - 0.0).abs() < 0.01);
    client.update(Duration::ZERO);
    let alpha = client.update(Duration::from_nanos(8_333_333));
    assert!((alpha - 0.5).abs() < 0.01, "expected ~0.5, got {alpha}");
}

#[test]
fn interpolate_returns_empty_when_no_snapshots() {
    let (transport, _peer) = InMemoryTransport::pair();
    let client = client(transport);
    assert!(client.interpolate(0.5).transforms.is_empty());
}

#[test]
fn interpolate_skips_non_transform_payloads() {
    let (client_transport, mut peer) = InMemoryTransport::pair();
    let mut client = client(client_transport);
    let mut crypto = connect(&mut client, &mut peer, Duration::ZERO);

    for tick in [1, 2] {
        send_sealed(
            &mut peer,
            &mut crypto,
            &keyframe_snapshot(tick, &[(0, vec![1, 0, 0, 0])]),
        );
        client.update(Duration::from_nanos(tick));
    }

    assert!(client.interpolate(0.5).transforms.is_empty());
}

#[test]
fn interpolate_lerps_transforms_between_snapshots() {
    let (client_transport, mut peer) = InMemoryTransport::pair();
    let mut client = client(client_transport);
    let mut crypto = connect(&mut client, &mut peer, Duration::ZERO);

    let entity_bits = (1u64 << 32) | 7;
    for (tick, x) in [(1u64, 0.0f64), (2, 10.0)] {
        let mut data = Vec::new();
        Transform::from_position(glam::DVec3::new(x, 1.0, -2.0)).encode(&mut data);
        let mut blob = Vec::new();
        crcbl_net::encode_entity_entry(&mut blob, entity_bits, &data);
        send_sealed(
            &mut peer,
            &mut crypto,
            &keyframe_snapshot(tick, &[(physics(), blob)]),
        );
        client.update(Duration::from_nanos(tick));
    }

    let state = client.interpolate(0.25);
    assert_eq!(state.transforms.len(), 1);
    let (bits, transform) = state.transforms[0];
    assert_eq!(bits, entity_bits);
    assert!((transform.position.x - 2.5).abs() < 1e-9);
    assert!((transform.position.y - 1.0).abs() < 1e-9);
    assert!((transform.position.z - -2.0).abs() < 1e-9);

    let newest = client.interpolate(1.0).transforms[0].1;
    assert!((newest.position.x - 10.0).abs() < 1e-9);
    let oldest = client.interpolate(0.0).transforms[0].1;
    assert!((oldest.position.x - 0.0).abs() < 1e-9);
}

#[test]
fn interpolate_keeps_entities_present_in_only_one_snapshot() {
    let (client_transport, mut peer) = InMemoryTransport::pair();
    let mut client = client(client_transport);
    let mut crypto = connect(&mut client, &mut peer, Duration::ZERO);

    let gone = (1u64 << 32) | 1;
    let appeared = (1u64 << 32) | 2;

    send_sealed(
        &mut peer,
        &mut crypto,
        &keyframe_snapshot(1, &[(physics(), transform_blob(&[(gone, 5.0)]))]),
    );
    client.update(Duration::ZERO);
    send_sealed(
        &mut peer,
        &mut crypto,
        &keyframe_snapshot(2, &[(physics(), transform_blob(&[(appeared, 7.0)]))]),
    );
    client.update(Duration::from_nanos(1));

    let state = client.interpolate(0.5);
    assert_eq!(state.transforms.len(), 2);
    assert_eq!(state.transforms[0].0, gone);
    assert!((state.transforms[0].1.position.x - 5.0).abs() < 1e-9);
    assert_eq!(state.transforms[1].0, appeared);
    assert!((state.transforms[1].1.position.x - 7.0).abs() < 1e-9);
}

/// **Only the physics system's entries are transforms.** Any sixteen
/// bytes decode as a quantized transform, so a component of that length in
/// another system — or a real transform filed under another id — must not
/// become an entity on screen.
#[test]
fn transforms_are_read_from_the_physics_system_alone() {
    let (client_transport, mut peer) = InMemoryTransport::pair();
    let mut client = client(client_transport);
    let mut crypto = connect(&mut client, &mut peer, Duration::ZERO);

    let entity = (1u64 << 32) | 3;
    let mut lookalike = Vec::new();
    crcbl_net::encode_entity_entry(&mut lookalike, (1u64 << 32) | 4, &[0x5A; 16]);
    send_sealed(
        &mut peer,
        &mut crypto,
        &keyframe_snapshot(
            1,
            &[
                (physics(), transform_blob(&[(entity, 2.0)])),
                (physics() ^ 1, transform_blob(&[((1u64 << 32) | 5, 9.0)])),
                (physics() ^ 2, lookalike),
            ],
        ),
    );
    client.update(Duration::ZERO);

    let state = client.interpolate(1.0);
    assert_eq!(client.baseline_entity_count(), 3, "all three arrived");
    assert_eq!(state.transforms.len(), 1, "{:?}", state.transforms);
    assert_eq!(state.transforms[0].0, entity);
    assert_eq!(state.transforms[0].1.position.x, 2.0);
}

/// **A game reads back the entities of the system it named, and no
/// other's.** Two systems arrive with an entity of the same bits; only
/// the named one's bytes come back, and a name nothing replicates reads
/// as nothing rather than as some other system.
#[test]
fn replicated_entities_are_read_from_the_named_system_alone() {
    let (client_transport, mut peer) = InMemoryTransport::pair();
    let mut client = client(client_transport);
    assert_eq!(client.replicated("field").count(), 0, "nothing applied");
    let mut crypto = connect(&mut client, &mut peer, Duration::ZERO);

    let mut field = Vec::new();
    crcbl_net::encode_entity_entry(&mut field, 7, &[1, 2, 3]);
    crcbl_net::encode_entity_entry(&mut field, 9, &[4]);
    let mut other = Vec::new();
    crcbl_net::encode_entity_entry(&mut other, 7, &[0xEE; 5]);
    send_sealed(
        &mut peer,
        &mut crypto,
        &keyframe_snapshot(
            1,
            &[
                (replicated_system_id("field"), field),
                (replicated_system_id("other"), other),
            ],
        ),
    );
    client.update(Duration::ZERO);

    let mut read: Vec<(u64, Vec<u8>)> = client
        .replicated("field")
        .map(|(bits, data)| (bits, data.to_vec()))
        .collect();
    read.sort_unstable();
    assert_eq!(read, vec![(7, vec![1, 2, 3]), (9, vec![4])]);
    assert_eq!(client.replicated("nothing").count(), 0);
}

// ── A link still coming up ─────────────────────────────────────────────

/// A transport that answers its first `refusals` sends with backpressure,
/// as a `UdpTransport` does before its hello reply arrives.
struct ComingUp {
    inner: InMemoryTransport,
    refusals: u32,
}

impl ComingUp {
    fn refuse(&mut self) -> Result<(), TransportError> {
        if self.refusals == 0 {
            return Ok(());
        }
        self.refusals -= 1;
        Err(TransportError::Backpressure)
    }
}

impl Transport for ComingUp {
    fn send_reliable(&mut self, msg: Message) -> Result<(), TransportError> {
        self.refuse()?;
        self.inner.send_reliable(msg)
    }

    fn send_unreliable(&mut self, msg: Message) -> Result<(), TransportError> {
        self.refuse()?;
        self.inner.send_unreliable(msg)
    }

    fn recv(&mut self) -> Result<Option<Message>, TransportError> {
        self.inner.recv()
    }

    fn is_connected(&self) -> bool {
        self.inner.is_connected()
    }
}

/// **A link still coming up is not an error.** The hello waits for the
/// update on which the transport takes it, and nothing is counted.
#[test]
fn a_hello_refused_with_backpressure_goes_on_a_later_update_uncounted() {
    const REFUSALS: u32 = 3;
    let (inner, mut peer) = InMemoryTransport::pair();
    let mut client = Client::new_with_compatibility(
        World::new(),
        ComingUp {
            inner,
            refusals: REFUSALS,
        },
        60,
        COMPATIBILITY,
        PlayerId::from_seed(114),
    );
    let mut now = Duration::ZERO;
    for _ in 0..REFUSALS {
        client.update(now);
        assert!(peer.recv().unwrap().is_none(), "nothing left yet");
        now += TICK;
    }
    client.update(now);
    let hello = peer
        .recv()
        .unwrap()
        .expect("the hello, once the link takes it");
    assert!(crcbl_net::decode_hello(&hello.payload).is_ok());
    assert_eq!(client.processing_error_count(), 0);
}

// ── Debug ──────────────────────────────────────────────────────────────

#[test]
fn the_clients_debug_output_names_it_and_reports_whether_it_is_connected() {
    let (transport, _peer) = InMemoryTransport::pair();
    let client = client(transport);
    let s = format!("{client:?}");
    assert!(s.contains("Client"));
    assert!(s.contains("connected"));
}
