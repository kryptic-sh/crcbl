//! Sending console sets and scene edits to the server.

use super::*;

/// Why [`Client::send_console_set`] sent nothing.
#[derive(Debug)]
pub enum ConsoleSetNotSent {
    /// No session yet, or it ended: there is no key to seal the set under,
    /// and a server would refuse anything sent without one.
    NotInSession,
    /// The name or the value is longer than a console set carries.
    TooLong(ConsoleTextTooLong),
    /// The session's key has sealed all it may.
    Seal(AuthError),
    /// The transport refused the message.
    Transport(TransportError),
}

impl fmt::Display for ConsoleSetNotSent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotInSession => f.write_str("not in a session with a server yet"),
            Self::TooLong(error) => write!(f, "{error}"),
            Self::Seal(error) => write!(f, "the set could not be sealed: {error}"),
            Self::Transport(error) => write!(f, "the transport refused the set: {error}"),
        }
    }
}

impl std::error::Error for ConsoleSetNotSent {}

/// Why [`Client::send_edit`] sent nothing.
#[derive(Debug)]
pub enum EditNotSent {
    /// No session yet, or it ended: there is no key to seal the edit under,
    /// and a server would refuse anything sent without one.
    NotInSession,
    /// The operation is longer than an edit request carries.
    TooLong(EditTooLong),
    /// The session's key has sealed all it may.
    Seal(AuthError),
    /// The transport refused the message.
    Transport(TransportError),
}

impl fmt::Display for EditNotSent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotInSession => f.write_str("not in a session with a server yet"),
            Self::TooLong(error) => write!(f, "{error}"),
            Self::Seal(error) => write!(f, "the edit could not be sealed: {error}"),
            Self::Transport(error) => write!(f, "the transport refused the edit: {error}"),
        }
    }
}

impl std::error::Error for EditNotSent {}

impl<T: Transport> Client<T> {
    /// Send a console set of a simulation variable to the server, sealed and
    /// on the reliable channel, as a `ClientToServer::Command`. The server
    /// applies it at the start of its next tick, or refuses it — it takes
    /// sets only from the host's own player — and answers either way through
    /// [`Client::console_replies`].
    ///
    /// # Errors
    ///
    /// [`ConsoleSetNotSent`], naming why nothing was sent: no session, a set
    /// too long for the wire, or the key or the transport refused it.
    pub fn send_console_set(&mut self, set: &ConsoleSet) -> Result<(), ConsoleSetNotSent> {
        if !self.handshake_complete {
            return Err(ConsoleSetNotSent::NotInSession);
        }
        let Some(crypto) = self.session_crypto.as_mut() else {
            return Err(ConsoleSetNotSent::NotInSession);
        };
        let data = crcbl_net::encode_console_set(set).map_err(ConsoleSetNotSent::TooLong)?;
        let payload =
            crcbl_net::encode_client_to_server(&crcbl_net::ClientToServer::Command { data });
        let sealed = crypto.seal(&payload).map_err(ConsoleSetNotSent::Seal)?;
        self.transport
            .send_reliable(Message::reliable(sealed))
            .map_err(ConsoleSetNotSent::Transport)
    }

    /// Send a scene edit to the server, sealed and on the reliable channel,
    /// as a `ClientToServer::Command`, and return the id its reply will
    /// name. `op` is the operation in `crcbl_scene::edit`'s wire form
    /// (`encode_op`): this client frames and seals it and reads none of it.
    ///
    /// A server serving a scene for editing applies it or refuses it and
    /// answers through [`Client::edit_replies`]; one that serves none refuses
    /// it as not editable. Every edit it applies, this client's included, is
    /// announced through [`Client::edit_notices`].
    ///
    /// # Errors
    ///
    /// [`EditNotSent`], naming why nothing was sent: no session, an operation
    /// too long for the wire, or the key or the transport refused it. No id is
    /// spent on a request that was not sent.
    pub fn send_edit(&mut self, op: Vec<u8>) -> Result<u64, EditNotSent> {
        self.send_edit_request(op, None)
    }

    /// [`send_edit`](Self::send_edit), as one edit of `gesture` — a drag's
    /// frame. The server folds a gesture's edits into one entry of its
    /// history, so one undo walks the whole drag back; the edit marked
    /// [`last`](EditGesture::last) ends it, and so does any other edit this
    /// client or another sends, and this client's link going down. Each of
    /// the gesture's notices names the gesture the server recorded it in
    /// ([`EditNotice::gesture`](crcbl_net::EditNotice::gesture)).
    ///
    /// The id is this client's own: a fresh one for each gesture, which the
    /// server compares only with this client's.
    ///
    /// # Errors
    ///
    /// As [`send_edit`](Self::send_edit).
    pub fn send_edit_in(&mut self, op: Vec<u8>, gesture: EditGesture) -> Result<u64, EditNotSent> {
        self.send_edit_request(op, Some(gesture))
    }

    fn send_edit_request(
        &mut self,
        op: Vec<u8>,
        gesture: Option<EditGesture>,
    ) -> Result<u64, EditNotSent> {
        if !self.handshake_complete {
            return Err(EditNotSent::NotInSession);
        }
        let Some(crypto) = self.session_crypto.as_mut() else {
            return Err(EditNotSent::NotInSession);
        };
        let request_id = self.next_edit_request;
        let data = crcbl_net::encode_edit_request(&EditRequest {
            request_id,
            gesture,
            op,
        })
        .map_err(EditNotSent::TooLong)?;
        let payload =
            crcbl_net::encode_client_to_server(&crcbl_net::ClientToServer::Command { data });
        let sealed = crypto.seal(&payload).map_err(EditNotSent::Seal)?;
        self.transport
            .send_reliable(Message::reliable(sealed))
            .map_err(EditNotSent::Transport)?;
        self.next_edit_request = self.next_edit_request.wrapping_add(1);
        Ok(request_id)
    }
}
