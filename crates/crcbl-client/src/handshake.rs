//! The handshake with a server: hellos, replies, and reconnecting.

use super::*;

/// How long the client waits for a handshake reply before assuming the hello
/// (or its answer) was lost and trying again.
pub(super) const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(2);
/// First retry delay after a retryable rejection; doubles per attempt.
pub(super) const HANDSHAKE_RETRY_BASE: Duration = Duration::from_millis(250);
/// Ceiling on the retry delay.
const HANDSHAKE_RETRY_MAX: Duration = Duration::from_secs(8);
/// How long an accepted session has to open one message before the client
/// concludes the key it derived is not the one the server holds.
pub(super) const SESSION_PROOF_TIMEOUT: Duration = Duration::from_secs(5);

impl<T: Transport> Client<T> {
    /// Request a fresh handshake or resume the accepted session on a replacement
    /// transport. The caller must provide a newly connected transport.
    pub fn reconnect(&mut self, transport: T) {
        self.transport = transport;
        self.session_ended = None;
        self.outstanding_handshake_generation = None;
        self.hello_sent_at = None;
        self.handshake_deadline = None;
        self.handshake_retry_at = None;
        self.handshake_attempts = 0;
        self.handshake_token_rejections = 0;
        self.handshake_complete = false;
        self.handshake_refusal = None;
        self.session_crypto = None;
        self.session_proof_deadline = None;
        self.unproven_sessions = 0;
        // The parts of a fetch went with the old link, and a server drops the
        // stream with it.
        self.scene_assembly = None;
    }

    /// Send a hello when one is due.
    ///
    /// An outstanding hello that goes unanswered times out rather than
    /// blocking every future attempt, and a retryable rejection backs off
    /// rather than latching.
    pub(super) fn drive_handshake(&mut self) {
        self.expire_unproven_session();
        if self.handshake_complete || self.handshake_blocked() || self.session_ended.is_some() {
            return;
        }
        if let Some(deadline) = self.handshake_deadline
            && self.now >= deadline
        {
            // The wait itself is the backoff — one hello per timeout is
            // already a bounded rate — so this retries immediately rather
            // than stacking another delay on top.
            self.outstanding_handshake_generation = None;
            self.handshake_deadline = None;
            self.handshake_retry_at = None;
        }
        if self.outstanding_handshake_generation.is_some() {
            return;
        }
        if self
            .handshake_retry_at
            .is_some_and(|retry_at| self.now < retry_at)
        {
            return;
        }
        self.send_hello();
    }

    /// Give up on a session whose key has never opened a message.
    ///
    /// An `Accept` is unauthenticated by design, so anyone who can reach this
    /// client and name the outstanding generation completes the handshake with
    /// a resume token of their choosing. Nothing distinguishes that from the
    /// real thing at the time it arrives — but the key derived from a forged
    /// token opens nothing, so every genuine snapshot afterwards fails its MAC
    /// and the client sits authenticated to nobody. That state used to be
    /// permanent: `handshake_complete` stops the hellos, and the failures land
    /// in `auth_failure_count`, which nothing but a test reads.
    ///
    /// So an accepted session gets [`SESSION_PROOF_TIMEOUT`] to open one
    /// message. If none does, the session is discarded and the handshake runs
    /// again — and on the second such session in a row the resume token goes
    /// with it, which is the `INVALID_SESSION_TOKEN` path's rule and is two
    /// rather than one for its reason: a server that merely fell quiet must
    /// not cost a still-valid credential.
    fn expire_unproven_session(&mut self) {
        let Some(deadline) = self.session_proof_deadline else {
            return;
        };
        if self.now < deadline {
            return;
        }
        self.session_proof_deadline = None;
        self.session_crypto = None;
        self.handshake_complete = false;
        self.unproven_sessions = self.unproven_sessions.saturating_add(1);
        if self.unproven_sessions >= 2 {
            self.resume_token = None;
            self.session_id = None;
            self.unproven_sessions = 0;
        }
        self.schedule_handshake_retry();
    }

    fn schedule_handshake_retry(&mut self) {
        self.handshake_attempts = self.handshake_attempts.saturating_add(1);
        let backoff = HANDSHAKE_RETRY_BASE
            .checked_mul(
                1u32.checked_shl(self.handshake_attempts - 1)
                    .unwrap_or(u32::MAX),
            )
            .unwrap_or(HANDSHAKE_RETRY_MAX)
            .min(HANDSHAKE_RETRY_MAX);
        self.handshake_retry_at = Some(self.now.saturating_add(backoff));
    }

    /// Send a fresh or resume handshake.
    ///
    /// # Panics
    ///
    /// Panics if the 2^64 generation space is exhausted, which would otherwise
    /// let a stale reply be matched against a new hello.
    pub(super) fn send_hello(&mut self) {
        self.handshake_generation = self
            .handshake_generation
            .checked_add(1)
            .expect("handshake generation exhausted; recreate the client");
        let generation = self.handshake_generation;
        let result = self
            .transport
            .send_reliable(Message::reliable(crcbl_net::encode_hello(&Hello {
                protocol_version: self.compatibility.protocol_version,
                engine_build_id: self.compatibility.engine_build_id,
                schema_hash: self.compatibility.schema_hash,
                generation,
                player: self.player,
                session_token: self.resume_token,
            })));
        match result {
            Ok(()) => {
                self.outstanding_handshake_generation = Some(generation);
                self.hello_sent_at = Some(self.now);
                self.handshake_deadline = Some(self.now.saturating_add(HANDSHAKE_TIMEOUT));
            }
            // A link still coming up — a `UdpTransport` before its hello
            // reply, a `SteamTransport` before Steam connects — answers a send
            // with backpressure. Nothing went wrong: the hello goes on the
            // next update, when the link may take it.
            Err(TransportError::Backpressure) => {}
            Err(_) => self.processing_error_count += 1,
        }
    }

    pub(super) fn handle_handshake_result(&mut self, payload: &[u8]) {
        let Ok(result) = crcbl_net::decode_handshake_result(payload) else {
            self.processing_error_count += 1;
            return;
        };
        let generation = match &result {
            HandshakeResult::Accept { generation, .. }
            | HandshakeResult::Reject { generation, .. } => *generation,
        };
        if self.outstanding_handshake_generation != Some(generation) {
            self.processing_error_count += 1;
            return;
        }
        self.outstanding_handshake_generation = None;
        self.handshake_deadline = None;
        match result {
            HandshakeResult::Accept {
                session_id,
                resume_token,
                server_tick,
                ..
            } => {
                let round_trip = self
                    .hello_sent_at
                    .map_or(Duration::ZERO, |sent| self.now.saturating_sub(sent));
                self.input_lead.accept(server_tick, self.now, round_trip);
                self.session_id = Some(session_id);
                self.resume_token = Some(resume_token);
                // The resume token is the shared secret; deriving the channel
                // from it is what makes every later message checkable.
                self.session_crypto = Some(SessionCrypto::from_token(&resume_token));
                self.handshake_complete = true;
                self.handshake_attempts = 0;
                self.handshake_token_rejections = 0;
                self.handshake_retry_at = None;
                // The `Accept` proves nothing on its own — it is unauthenticated
                // — so the session is on the clock until a message opens.
                self.session_proof_deadline = Some(self.now.saturating_add(SESSION_PROOF_TIMEOUT));
            }
            HandshakeResult::Reject { reason, .. } => {
                self.processing_error_count += 1;
                if reason.is_permanent() {
                    self.handshake_refusal = Some(reason);
                } else if reason.code == RejectReason::INVALID_SESSION_TOKEN
                    && self.resume_token.is_some()
                {
                    // The server no longer recognises this session's resume
                    // token (a restart, or a rotation this client missed).
                    // Re-sending it forever is the wedge this branch exists to
                    // break: after two consecutive such rejections, drop the
                    // token and let the next hello be a fresh join. Two rather
                    // than one, so a single forged reject cannot throw away a
                    // still-valid resume credential.
                    self.handshake_token_rejections =
                        self.handshake_token_rejections.saturating_add(1);
                    if self.handshake_token_rejections >= 2 {
                        self.resume_token = None;
                        self.session_id = None;
                        self.handshake_token_rejections = 0;
                    }
                    self.schedule_handshake_retry();
                } else {
                    self.handshake_token_rejections = 0;
                    self.schedule_handshake_retry();
                }
            }
        }
    }
}
