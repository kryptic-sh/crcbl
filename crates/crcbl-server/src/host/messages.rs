//! Messages to peers: events, edit replies and notices, and scene fetches.

use super::*;

impl Host {
    /// Send `data` to `peer` as a [`ServerToClient::Event`], sealed with its
    /// session's key and on the reliable channel, so it arrives once, whole
    /// and in order with the handshake and everything else sent reliably —
    /// which is what a game sends a newly [`Joined`](PeerEvent::Joined) peer
    /// the state it needs before its first snapshot means anything, and
    /// sends again when it is [`Reaccepted`](PeerEvent::Reaccepted). The
    /// client reads it with `crcbl_client::Client::events`.
    ///
    /// # Errors
    ///
    /// [`EventNotSent`], naming why: `peer` is not a session of this host,
    /// its link is down, `data` is past what a client reads, or the key or
    /// the transport refused it. Nothing was sent.
    ///
    /// [`ServerToClient::Event`]: crcbl_net::ServerToClient::Event
    pub fn send_event(&mut self, peer: PeerId, data: Vec<u8>) -> Result<(), EventNotSent> {
        let limit = crcbl_net::codec::MAX_FIELD_BYTES;
        if data.len() > limit {
            return Err(EventNotSent::TooLarge {
                size: data.len(),
                limit,
            });
        }
        let payload =
            crcbl_net::encode_server_to_client(&crcbl_net::ServerToClient::Event { data });
        self.send_sealed(peer, &payload)
    }

    /// Hold every edit a peer sends for [`take_edit_requests`](Self::take_edit_requests)
    /// from now on, rather than refusing it as not editable — what a server
    /// serving a scene for editing says once, before any peer connects. The
    /// caller applies each, answers it with
    /// [`send_edit_reply`](Self::send_edit_reply), and announces what applied
    /// with [`broadcast_edit_notice`](Self::broadcast_edit_notice).
    pub fn serve_edits(&mut self) {
        self.serving_edits = true;
    }

    /// Take the edits peers sent since the last call, each with the peer that
    /// sent it, in the order the host read them — peers in admission order,
    /// each peer's in arrival order. Empty for a host serving no scene, which
    /// has refused them already. Taken after each [`update`](Self::update);
    /// the inbound budgets bound how many one update can hold.
    pub fn take_edit_requests(&mut self) -> Vec<(PeerId, EditRequest)> {
        std::mem::take(&mut self.edit_requests)
    }

    /// Answer one of `peer`'s edits, sealed with its session's key and on the
    /// reliable channel, which the client reads with
    /// `crcbl_client::Client::edit_replies`.
    ///
    /// # Errors
    ///
    /// [`EventNotSent`], naming why: `peer` is not a session of this host,
    /// its link is down, the refusal's message is past what a client reads,
    /// or the key or the transport refused it. Nothing was sent.
    pub fn send_edit_reply(&mut self, peer: PeerId, reply: &EditReply) -> Result<(), EventNotSent> {
        let payload =
            crcbl_net::encode_edit_reply(reply).map_err(|too_long| EventNotSent::TooLarge {
                size: too_long.len,
                limit: too_long.limit,
            })?;
        self.send_sealed(peer, &payload)
    }

    /// Tell every connected peer of an edit the caller applied — its author
    /// included, so every copy of the scene follows the same way — sealed
    /// and on the reliable channel, which a client reads with
    /// `crcbl_client::Client::edit_notices`. Returns how many peers it was
    /// sent to. A peer whose link is down is passed over, and a send that
    /// fails is counted in [`processing_error_count`](Self::processing_error_count):
    /// either way that peer's copy misses this edit, which the notice's
    /// revision lets it see.
    ///
    /// # Errors
    ///
    /// [`EditTooLong`] for an operation past
    /// [`MAX_EDIT_OP_BYTES`](crcbl_net::MAX_EDIT_OP_BYTES), sent to nobody —
    /// which an operation read off a request never is, the two sharing the
    /// limit.
    pub fn broadcast_edit_notice(&mut self, notice: &EditNotice) -> Result<usize, EditTooLong> {
        let payload = crcbl_net::encode_edit_notice(notice)?;
        let mut sent = 0;
        for peer in &mut self.peers {
            if !peer.is_connected() {
                continue;
            }
            let Some(transport) = peer.transport.as_mut() else {
                continue;
            };
            if peer
                .link
                .send_edit_notice(transport.as_mut(), &payload, &mut self.counters)
            {
                sent += 1;
            }
        }
        Ok(sent)
    }

    /// Take the scene fetches peers sent since the last call, each with the
    /// peer that sent it and the id it numbered it with, in the order the
    /// host read them. Each is answered with [`send_scene`](Self::send_scene)
    /// or [`refuse_scene_fetch`](Self::refuse_scene_fetch); until it is, a
    /// further fetch from that peer is refused as busy, as one is while its
    /// scene is being sent. Empty for a host serving no scene, which has
    /// refused them already.
    pub fn take_scene_fetches(&mut self) -> Vec<(PeerId, u64)> {
        std::mem::take(&mut self.scene_fetches)
    }

    /// Answer `peer`'s fetch `fetch_id` with `scene` — the scene's files as
    /// [`encode_scene_files`](crcbl_net::encode_scene_files) wrote them, at
    /// `revision` — sent a part at a time, sealed and on the reliable
    /// channel, which the client reads with
    /// `crcbl_client::Client::scene_fetches`. The parts go from the next
    /// [`update`](Self::update) on, at [`SCENE_FETCH_BYTES_PER_SECOND`]; a
    /// part the key or the transport refuses ends the stream and is counted
    /// in [`processing_error_count`](Self::processing_error_count), and the
    /// stream is dropped if the peer's link drops. Either way the client's
    /// fetch never completes, and it fetches again.
    ///
    /// # Errors
    ///
    /// [`EventNotSent`], naming why nothing will be sent: `peer` is not a
    /// session of this host, its link is down, or `scene` is empty or past
    /// [`MAX_SCENE_BYTES`](crcbl_net::MAX_SCENE_BYTES). The fetch is answered
    /// either way: the peer may fetch again.
    pub fn send_scene(
        &mut self,
        peer: PeerId,
        fetch_id: u64,
        revision: u64,
        scene: Vec<u8>,
    ) -> Result<(), EventNotSent> {
        let now = self.now;
        let target = self.answer_fetch(peer)?;
        if crcbl_net::scene_part(revision, &scene, 0).is_none() {
            return Err(EventNotSent::TooLarge {
                size: scene.len(),
                limit: crcbl_net::MAX_SCENE_BYTES,
            });
        }
        target.scene_stream = Some(SceneStream::new(fetch_id, revision, scene, now));
        Ok(())
    }

    /// Answer `peer`'s fetch `fetch_id` with a refusal, sealed and on the
    /// reliable channel.
    ///
    /// # Errors
    ///
    /// [`EventNotSent`], naming why: `peer` is not a session of this host,
    /// its link is down, `message` is past what a client reads, or the key or
    /// the transport refused it. The fetch is answered either way.
    pub fn refuse_scene_fetch(
        &mut self,
        peer: PeerId,
        fetch_id: u64,
        reason: EditRefusal,
        message: String,
    ) -> Result<(), EventNotSent> {
        self.answer_fetch(peer)?;
        let reply = SceneReply {
            fetch_id,
            outcome: SceneOutcome::Refused { reason, message },
        };
        let payload =
            crcbl_net::encode_scene_reply(&reply).map_err(|too_long| EventNotSent::TooLarge {
                size: too_long.len,
                limit: too_long.limit,
            })?;
        self.send_sealed(peer, &payload)
    }

    /// `peer`, its waiting fetch answered, if it is connected — what both
    /// answers to a fetch start with.
    fn answer_fetch(&mut self, peer: PeerId) -> Result<&mut Peer, EventNotSent> {
        let Some(target) = self.peers.iter_mut().find(|p| p.id == peer) else {
            return Err(EventNotSent::NoSuchPeer(peer));
        };
        target.fetch_waiting = false;
        if !target.is_connected() {
            return Err(EventNotSent::NotConnected(peer));
        }
        Ok(target)
    }

    /// Seal `payload` with `peer`'s session key and send it on the reliable
    /// channel — the body [`send_event`](Self::send_event),
    /// [`send_edit_reply`](Self::send_edit_reply) and
    /// [`refuse_scene_fetch`](Self::refuse_scene_fetch) share.
    fn send_sealed(&mut self, peer: PeerId, payload: &[u8]) -> Result<(), EventNotSent> {
        let Some(target) = self.peers.iter_mut().find(|p| p.id == peer) else {
            return Err(EventNotSent::NoSuchPeer(peer));
        };
        if !target.is_connected() {
            return Err(EventNotSent::NotConnected(peer));
        }
        // A connected session was keyed when it was admitted or resumed, so
        // both of these are there whenever `is_connected` holds.
        let (Some(transport), Some(crypto)) = (
            target.transport.as_mut(),
            target.link.session_crypto.as_mut(),
        ) else {
            return Err(EventNotSent::NotConnected(peer));
        };
        let sealed = crypto.seal(payload).map_err(EventNotSent::Seal)?;
        transport
            .send_reliable(crcbl_net::Message::reliable(sealed))
            .map_err(EventNotSent::Transport)
    }

    /// Take the session changes since the last call, oldest first.
    pub fn events(&mut self) -> impl Iterator<Item = PeerEvent> + '_ {
        self.events.drain()
    }
}
