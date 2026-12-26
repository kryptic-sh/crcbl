//! Receiving from the server: sealed snapshots, control messages, and acks.

use super::*;

impl<T: Transport> Client<T> {
    /// Charge one inbound message against its channel's budget, returning
    /// whether the caller may keep reading.
    fn charge_inbound_budget(&mut self, kind: MessageKind, bytes: usize) -> bool {
        let now = self.now;
        let bytes = u64::try_from(bytes).unwrap_or(u64::MAX);
        let limiter = match kind {
            MessageKind::Reliable => &mut self.reliable_rate_limiter,
            MessageKind::Unreliable => &mut self.unreliable_rate_limiter,
        };
        match limiter.allow(now, bytes) {
            Ok(()) => true,
            Err((messages_limited, bytes_limited)) => {
                self.rate_limited_message_count = self
                    .rate_limited_message_count
                    .saturating_add(u64::from(messages_limited));
                self.rate_limited_byte_count = self
                    .rate_limited_byte_count
                    .saturating_add(u64::from(bytes_limited));
                false
            }
        }
    }

    /// Drain available messages from the transport, apply snapshots to the
    /// local baseline, and buffer the state each one reconstructs.
    pub(super) fn recv_snapshots(&mut self) -> Result<(), TransportError> {
        // Sectors whose baseline needs re-announcing because the server is
        // delta-encoding against a tick this client does not hold. At most one
        // repair ack per sector per drain, so a flood of mismatched deltas
        // cannot be turned into a flood of acks.
        let mut repairs: HashMap<SectorId, TickId> = HashMap::new();

        while let Some(msg) = self.transport.recv()? {
            if !self.charge_inbound_budget(msg.kind, msg.payload.len()) {
                break;
            }
            if self.session_ended.is_some() {
                // The server ended this session and closes the link next;
                // what it sent before that — snapshots overtaken by the
                // reliable session-end — belongs to a session that is over.
                // Not an error, so not counted.
                continue;
            }
            match (msg.payload.first().copied(), msg.kind) {
                (Some(crcbl_net::codec::ACCEPT_TAG | crcbl_net::codec::REJECT_TAG), _) => {
                    self.handle_handshake_result(&msg.payload);
                }
                // A sealed delta has no tag byte of its own; the channel is
                // what tells it from a sealed control message.
                (Some(crcbl_net::auth::AUTH_TAG), MessageKind::Unreliable) => {
                    self.handle_sealed_snapshot(&msg.payload, &mut repairs);
                }
                (Some(crcbl_net::auth::AUTH_TAG), MessageKind::Reliable) => {
                    self.handle_sealed_control(&msg.payload);
                }
                _ => self.processing_error_count += 1,
            }
        }

        for (sector, tick) in repairs {
            self.send_ack(sector, tick);
        }
        Ok(())
    }

    /// Open a sealed control message: the server ending the session, an
    /// event for the game, the answer to a console set or an edit, the
    /// notice of an edit applied, or a part of a scene fetch.
    fn handle_sealed_control(&mut self, envelope: &[u8]) {
        let Some(crypto) = self.session_crypto.as_mut() else {
            self.auth_failure_count += 1;
            return;
        };
        let Ok(payload) = crypto.open(envelope) else {
            self.auth_failure_count += 1;
            return;
        };
        if payload.first() == Some(&crcbl_net::codec::EVENT_TAG) {
            let event = crcbl_net::decode_server_to_client(payload);
            // As an opened snapshot does: the MAC verified, so the session
            // is the real server's.
            self.session_proof_deadline = None;
            self.unproven_sessions = 0;
            match event {
                Ok(crcbl_net::ServerToClient::Event { data }) => self.queue_event(data),
                Ok(crcbl_net::ServerToClient::Snapshot { .. }) | Err(_) => {
                    self.processing_error_count += 1;
                }
            }
            return;
        }
        let opened = match payload.first().copied() {
            Some(crcbl_net::codec::CONSOLE_REPLY_TAG) => crcbl_net::decode_console_reply(payload)
                .map(|reply| hold(&mut self.console_replies, reply)),
            Some(crcbl_net::codec::EDIT_REPLY_TAG) => crcbl_net::decode_edit_reply(payload)
                .map(|reply| hold(&mut self.edit_replies, reply)),
            Some(crcbl_net::codec::EDIT_NOTICE_TAG) => crcbl_net::decode_edit_notice(payload)
                .map(|notice| hold(&mut self.edit_notices, notice)),
            Some(crcbl_net::codec::SCENE_REPLY_TAG) => {
                crcbl_net::decode_scene_reply(payload).map(|reply| self.take_scene_reply(reply))
            }
            _ => {
                self.handle_session_end(payload);
                return;
            }
        };
        self.session_proof_deadline = None;
        self.unproven_sessions = 0;
        match opened {
            Ok(true) => {}
            Ok(false) => self.dropped_event_count = self.dropped_event_count.saturating_add(1),
            Err(_) => self.processing_error_count += 1,
        }
    }

    /// The session-end message, the one sealed control message left once the
    /// rest are dispatched — anything else is counted as a processing error.
    fn handle_session_end(&mut self, payload: &[u8]) {
        let Ok(reason) = crcbl_net::decode_session_ended(payload) else {
            self.processing_error_count += 1;
            return;
        };
        // The session is over and its credential with it: nothing is sent
        // under its key again, and no hello offers its token to resume.
        self.session_ended = Some(reason);
        self.session_crypto = None;
        self.session_proof_deadline = None;
        self.resume_token = None;
        self.session_id = None;
        self.handshake_complete = false;
    }

    /// Hold one event for [`Client::events`], or drop it once
    /// [`MAX_QUEUED_EVENTS`] are waiting. The newest is the one dropped, for
    /// the reason the server refuses the newest input frame past its cap: the
    /// ones held are what the game is about to read, in the order sent.
    fn queue_event(&mut self, data: Vec<u8>) {
        if self.events.len() >= MAX_QUEUED_EVENTS {
            self.dropped_event_count = self.dropped_event_count.saturating_add(1);
            return;
        }
        self.events.push(data);
    }

    fn handle_sealed_snapshot(&mut self, envelope: &[u8], repairs: &mut HashMap<SectorId, TickId>) {
        let Some(crypto) = self.session_crypto.as_mut() else {
            self.auth_failure_count += 1;
            return;
        };
        let payload = match crypto.open(envelope) {
            Ok(payload) => payload.to_vec(),
            Err(_) => {
                self.auth_failure_count += 1;
                return;
            }
        };
        // The MAC verified, so the sender holds this session's key: the
        // handshake that produced it was the real server's, and the session has
        // proved itself for good.
        self.last_snapshot_bytes = envelope.len();
        self.session_proof_deadline = None;
        self.unproven_sessions = 0;
        // The same fact retires the hostile-input system cap here.
        let delta = match crcbl_net::decode_delta(&payload, Trust::Authenticated) {
            Ok(delta) => delta,
            Err(_) => {
                self.processing_error_count += 1;
                return;
            }
        };
        // About this client's inputs, not the sector's state: taken from any
        // snapshot that opens, whether or not its state is applied.
        if let Some(timing) = delta.input_timing {
            self.input_lead.observe(timing, self.now);
        }

        let sector = delta.sector;
        if !self.subscribed_sectors.contains(&sector) {
            self.processing_error_count += 1;
            return;
        }
        // Applied in place, not to a copy: `DeltaCodec::apply` validates the
        // whole delta before it writes anything, so a rejected one leaves this
        // baseline exactly as it was. Cloning it here would have put a second
        // copy of the full state on the path of every packet.
        let baseline = self.baselines.entry(sector).or_insert_with(|| {
            Baseline::from_snapshot(TickId::ZERO, &[], Trust::Authenticated)
                .expect("empty snapshot is valid")
        });
        if delta.tick <= baseline.tick {
            // A duplicate, or a snapshot another overtook: never buffered,
            // but an overtaken one still takes its place in the playout
            // clock's snapshot interval, which reordering would otherwise
            // read as a slower cadence.
            self.playout.observe(delta.tick, self.now);
            return;
        }
        if delta.is_keyframe && delta.baseline_tick.is_some() {
            self.processing_error_count += 1;
            return;
        }
        if !delta.is_keyframe && delta.baseline_tick != Some(baseline.tick) {
            // The server is encoding against a baseline this client does not
            // hold — older, newer, or one it never received. Re-announce what
            // it does hold, whichever it is. Only announcing for an *older*
            // baseline left the newer case with no way out at all: the client
            // rejected every delta in silence and the server never learned
            // why. If the announcement does not help either (the server has
            // evicted that tick), the server's own stall detector sends a
            // keyframe.
            if baseline.tick > TickId::ZERO {
                repairs.insert(sector, baseline.tick);
            }
            return;
        }

        if DeltaCodec::apply(&delta, baseline, Trust::Authenticated).is_err() {
            self.processing_error_count += 1;
            return;
        }

        let frame = frame_from_baseline(baseline);
        self.send_ack(sector, delta.tick);

        // Only a delta newer than the baseline gets this far, and the
        // baseline's tick is the newest frame's, so the buffer stays in tick
        // order: a duplicate, or a snapshot another overtook, was dropped
        // above.
        let buffered = self.frames.entry(sector).or_default();
        buffered.push_back(frame);
        if buffered.len() > self.frame_capacity {
            buffered.pop_front();
        }
        self.playout.observe(delta.tick, self.now);
    }

    fn send_ack(&mut self, sector: SectorId, tick: TickId) {
        if self
            .send_authenticated(crcbl_net::encode_ack(sector, tick))
            .is_err()
        {
            self.processing_error_count += 1;
        }
    }
}
