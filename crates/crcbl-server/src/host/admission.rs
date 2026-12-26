//! Admission: pending transports, the hello that admits or resumes them, and bans.

use super::*;

impl Host {
    /// Read every pending transport up to its first hello, and act on it.
    pub(super) fn drain_pending(&mut self) {
        let mut index = 0;
        while index < self.pending.len() {
            let Some(hello) = self.next_hello(index) else {
                index += 1;
                continue;
            };
            let pending = self.pending.remove(index);
            if let Some(pending) = self.admit(pending, &hello) {
                self.pending.insert(index, pending);
                index += 1;
            }
        }
    }

    /// The next hello on pending transport `index`, discarding (and counting)
    /// anything else it sent.
    fn next_hello(&mut self, index: usize) -> Option<Hello> {
        let pending = &mut self.pending[index];
        loop {
            let msg = match pending.transport.recv() {
                Ok(Some(msg)) => msg,
                Ok(None) | Err(TransportError::Disconnected) => return None,
                Err(_) => {
                    self.counters.processing_errors += 1;
                    return None;
                }
            };
            if !peer::charge(
                &mut pending.limiter,
                msg.payload.len(),
                self.now,
                &mut self.counters,
            ) {
                return None;
            }
            match msg.payload.first().copied() {
                Some(crcbl_net::codec::HELLO_TAG) => match crcbl_net::decode_hello(&msg.payload) {
                    Ok(hello) => {
                        pending.last_heard = self.now;
                        return Some(hello);
                    }
                    Err(_) => self.counters.processing_errors += 1,
                },
                // Sealed, but there is no session to hold the key yet.
                Some(crcbl_net::auth::AUTH_TAG) => self.counters.auth_failures += 1,
                _ => self.counters.processing_errors += 1,
            }
        }
    }

    /// Answer a pending transport's hello. Returns the transport when it
    /// stays pending — refused, but free to say hello again.
    fn admit(&mut self, mut pending: Pending, hello: &Hello) -> Option<Pending> {
        let tick = self.clock.tick();
        // The gate checks only compatibility; the credential it would echo
        // into an `Accept` is filled in below, so this placeholder is never
        // sent. Checked first, so an incompatible client learns that — which
        // is permanent — rather than a transient "full".
        let checked = self.handshake_gate.validate(
            hello,
            SessionId(0),
            ResumeToken::from_bytes([0; 32]),
            tick,
        );
        if matches!(checked, HandshakeResult::Reject { .. }) {
            self.reply(&mut pending, &checked);
            return Some(pending);
        }
        if let Some(reason) = self.denylist.reason(hello.player) {
            let banned = banned(hello.generation, reason);
            self.reply(&mut pending, &banned);
            return Some(pending);
        }
        let resume_token = match peer::generate_resume_token() {
            Ok(token) => token,
            Err(error) => {
                self.counters.processing_errors += 1;
                self.reply(
                    &mut pending,
                    &peer::entropy_failure(hello.generation, error),
                );
                return Some(pending);
            }
        };
        match hello.session_token {
            None => self.admit_new(pending, hello, resume_token),
            Some(token) => self.resume(pending, hello, token, resume_token),
        }
    }

    fn admit_new(
        &mut self,
        mut pending: Pending,
        hello: &Hello,
        resume_token: ResumeToken,
    ) -> Option<Pending> {
        if let Some(index) = self
            .peers
            .iter()
            .position(|peer| peer.player == hello.player)
        {
            if self.peers[index].transport.is_some() {
                let duplicate = HandshakeResult::Reject {
                    generation: hello.generation,
                    reason: RejectReason {
                        code: RejectReason::DUPLICATE_PLAYER,
                        msg: format!(
                            "player {} is in a session of this host already",
                            hello.player
                        ),
                    },
                };
                self.reply(&mut pending, &duplicate);
                return Some(pending);
            }
            // Its link is down and it came back without the resume token: a
            // restarted client. The old session goes, and its place with it.
            let lost = self.peers.remove(index);
            self.events.push(PeerEvent::Left(lost.id), lost.player);
        }
        // A lost peer still holds its place: counting only the connected
        // ones would let a newcomer take it, and the lost peer's resume would
        // then make one more than the host allows.
        if self.peers.len() >= self.max_peers {
            let full = HandshakeResult::Reject {
                generation: hello.generation,
                reason: RejectReason {
                    code: RejectReason::SERVER_FULL,
                    msg: format!("the host holds its {} sessions", self.max_peers),
                },
            };
            self.reply(&mut pending, &full);
            return Some(pending);
        }
        let session_id = SessionId(self.next_session_id);
        let accept = HandshakeResult::Accept {
            generation: hello.generation,
            session_id,
            resume_token,
            server_tick: self.clock.tick(),
        };
        if !self.reply(&mut pending, &accept) {
            // A transport that cannot carry the accept cannot carry the
            // session either.
            return None;
        }
        self.next_session_id = self.next_session_id.wrapping_add(1);
        let mut link = PeerSession::new(
            session_id,
            &self.session_config,
            resume_token,
            self.rate_limit_config,
            self.now,
            crate::input_buffer::horizon_ticks(self.clock.tick_dt()),
        );
        link.session.begin_handshake();
        link.session
            .on_connected(hello.engine_build_id, hello.schema_hash);
        link.adopt_session_key();
        let id = PeerId(self.next_peer_id);
        self.next_peer_id = self.next_peer_id.wrapping_add(1);
        self.peers.push(Peer {
            id,
            player: hello.player,
            transport: Some(pending.transport),
            link,
            was_connected: false,
            snapshot_due: false,
            keyed_at: self.now,
            host_player: pending.host_player,
            fetch_waiting: false,
            scene_stream: None,
        });
        self.events.push(PeerEvent::Joined(id), hello.player);
        None
    }

    /// Re-attach a pending transport to the lost session its token names.
    fn resume(
        &mut self,
        mut pending: Pending,
        hello: &Hello,
        token: ResumeToken,
        rotated: ResumeToken,
    ) -> Option<Pending> {
        let Some(index) = self
            .peers
            .iter()
            .position(|peer| peer.link.resume_token == token)
        else {
            let reject = peer::invalid_session_token(hello.generation, "unknown session token");
            self.reply(&mut pending, &reject);
            return Some(pending);
        };
        let peer = &mut self.peers[index];
        if peer.player != hello.player {
            let reject = peer::invalid_session_token(
                hello.generation,
                "the session belongs to another player",
            );
            self.reply(&mut pending, &reject);
            return Some(pending);
        }
        if peer.link.session.state() != SessionState::Reconnecting {
            // Its owner is still connected: this is someone else holding the
            // token, or the owner on a second link. Either way the session
            // stays where it is.
            let reject = peer::invalid_session_token(
                hello.generation,
                "the session is connected on another link",
            );
            self.reply(&mut pending, &reject);
            return Some(pending);
        }
        if !peer
            .link
            .session
            .can_reconnect(self.now, hello.engine_build_id, hello.schema_hash)
        {
            peer.link.session.expire_if_timed_out(self.now);
            let reject =
                peer::invalid_session_token(hello.generation, "reconnect grace period expired");
            self.reply(&mut pending, &reject);
            self.remove_ended_sessions();
            return Some(pending);
        }
        let accept = HandshakeResult::Accept {
            generation: hello.generation,
            session_id: peer.link.session.session_id(),
            resume_token: rotated,
            server_tick: self.clock.tick(),
        };
        if !peer::send_handshake_result(pending.transport.as_mut(), &accept, &mut self.counters) {
            return None;
        }
        if peer
            .link
            .session
            .try_reconnect(self.now, hello.engine_build_id, hello.schema_hash)
        {
            // Rotating the token rotates the MAC key, which restarts the
            // replay counter space for the resumed session.
            peer.link.resume_token = rotated;
            peer.link.adopt_session_key();
            peer.keyed_at = self.now;
            peer.transport = Some(pending.transport);
            let (id, player) = (peer.id, peer.player);
            self.events.push(PeerEvent::Resumed(id), player);
        }
        None
    }

    fn reply(&mut self, pending: &mut Pending, result: &HandshakeResult) -> bool {
        peer::send_handshake_result(pending.transport.as_mut(), result, &mut self.counters)
    }

    /// The players this host refuses at the handshake.
    #[must_use]
    pub const fn denylist(&self) -> &Denylist {
        &self.denylist
    }

    /// Bans `player` for `reason` ([`Denylist::ban`]'s rules) and kicks the
    /// session they hold, if any, which is returned. From now on their hello
    /// is refused with [`RejectReason::BANNED`] and the reason, until
    /// [`unban`](Self::unban).
    pub fn ban(&mut self, player: PlayerId, reason: &str) -> Option<PeerId> {
        self.denylist.ban(player, reason);
        self.kick_banned().into_iter().next()
    }

    /// Lifts `player`'s ban; their next hello is answered as anyone's.
    /// Returns whether there was one.
    pub fn unban(&mut self, player: PlayerId) -> bool {
        self.denylist.unban(player)
    }

    /// Replaces the denylist with `denylist` — a server's file, read at
    /// start — and kicks every session whose player it bans. Returns the
    /// sessions kicked.
    pub fn set_denylist(&mut self, denylist: Denylist) -> Vec<PeerId> {
        self.denylist = denylist;
        self.kick_banned()
    }

    /// Kick every session whose player the denylist holds.
    fn kick_banned(&mut self) -> Vec<PeerId> {
        let banned: Vec<PeerId> = self
            .peers
            .iter()
            .filter(|peer| self.denylist.reason(peer.player).is_some())
            .map(|peer| peer.id)
            .collect();
        for &peer in &banned {
            self.kick(peer);
        }
        banned
    }
}

/// The refusal of a banned player, carrying the ban's reason.
fn banned(generation: u64, reason: &str) -> HandshakeResult {
    let msg = if reason.is_empty() {
        "banned from this server".to_owned()
    } else {
        format!("banned from this server: {reason}")
    };
    HandshakeResult::Reject {
        generation,
        reason: RejectReason {
            code: RejectReason::BANNED,
            msg,
        },
    }
}
