//! Error types for X11 connections, protocol replies, and RandR negotiation.

use core::ffi::c_int;
use core::fmt;

use crate::connection::RandrVersion;
#[cfg(doc)]
use crate::connection::{
    Connection,
    RandrExtension,
};
use crate::ffi::GenericError;

/// Why libxcb shut a connection: `xcb_connection_has_error`'s codes.
///
/// A connection that has one is dead for good — libxcb refuses every later
/// request on it — so there is nothing to retry on the same [`Connection`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ConnectionError {
    /// `XCB_CONN_ERROR`: the socket failed, or the server went away.
    Socket,
    /// `XCB_CONN_CLOSED_EXT_NOTSUPPORTED`: an extension the request needs is
    /// missing.
    ExtensionNotSupported,
    /// `XCB_CONN_CLOSED_MEM_INSUFFICIENT`.
    OutOfMemory,
    /// `XCB_CONN_CLOSED_REQ_LEN_EXCEED`: a request was longer than the server
    /// accepts.
    RequestTooLong,
    /// `XCB_CONN_CLOSED_PARSE_ERR`: the display name could not be parsed.
    ParseError,
    /// `XCB_CONN_CLOSED_INVALID_SCREEN`: the display name's screen number is
    /// not one the server has.
    InvalidScreen,
    /// `XCB_CONN_CLOSED_FDPASSING_FAILED`.
    FdPassingFailed,
    /// A code this crate does not know, as libxcb returned it.
    Other(c_int),
}

impl ConnectionError {
    /// The error `code` means, or `None` for `0`, which is a healthy
    /// connection.
    pub(crate) fn from_code(code: c_int) -> Option<Self> {
        Some(match code {
            0 => return None,
            1 => Self::Socket,
            2 => Self::ExtensionNotSupported,
            3 => Self::OutOfMemory,
            4 => Self::RequestTooLong,
            5 => Self::ParseError,
            6 => Self::InvalidScreen,
            7 => Self::FdPassingFailed,
            other => Self::Other(other),
        })
    }
}

impl fmt::Display for ConnectionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Socket => f.write_str("the connection to the X server failed"),
            Self::ExtensionNotSupported => f.write_str("an X extension libxcb needed is missing"),
            Self::OutOfMemory => f.write_str("libxcb ran out of memory"),
            Self::RequestTooLong => f.write_str("a request exceeded the server's maximum length"),
            Self::ParseError => f.write_str("the display name could not be parsed"),
            Self::InvalidScreen => f.write_str("the server has no such screen"),
            Self::FdPassingFailed => f.write_str("passing a file descriptor failed"),
            Self::Other(code) => write!(f, "libxcb connection error {code}"),
        }
    }
}

impl std::error::Error for ConnectionError {}

/// Why [`Connection::connect`] could not open a connection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConnectError {
    /// libxcb could not be loaded; the text is the loader's, for a log line.
    Library(&'static str),
    /// The display name contains a NUL byte.
    InvalidName,
    /// The server's connection setup describes more screens, depths or
    /// visuals than its own length holds: the server is broken or hostile.
    MalformedSetup,
    /// libxcb could not connect.
    Failed {
        /// The display asked for: the argument, or `DISPLAY` when it was
        /// `None` (itself `None` when that is unset).
        display: Option<String>,
        /// What libxcb reported.
        error: ConnectionError,
    },
}

impl fmt::Display for ConnectError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Library(detail) => f.write_str(detail),
            Self::InvalidName => f.write_str("the display name contains a NUL byte"),
            Self::MalformedSetup => f.write_str("the X server's connection setup is malformed"),
            Self::Failed {
                display: Some(name),
                error,
            } => write!(f, "cannot open display {name}: {error}"),
            Self::Failed {
                display: None,
                error,
            } => write!(f, "DISPLAY is not set: {error}"),
        }
    }
}

impl std::error::Error for ConnectError {}

/// An X protocol error: the server refused one request.
///
/// The connection stays usable. Which request is said by the opcodes: the
/// major opcode is the core request, or an extension's (RandR's is
/// [`RandrExtension::major_opcode`]), and the minor opcode is the request
/// within that extension.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct XError {
    /// The error number: a core error (`BadValue` is `2`, `BadMatch` `8`), or
    /// an extension's `first_error` plus its own number —
    /// [`RandrExtension::error_kind`] reads RandR's.
    pub error_code: u8,
    /// Major opcode of the refused request.
    pub major_opcode: u8,
    /// Minor opcode of the refused request.
    pub minor_opcode: u16,
    /// The resource id, value or atom the error is about.
    pub resource_id: u32,
    /// Full sequence number of the refused request.
    pub sequence: u32,
}

impl XError {
    pub(crate) const fn from_raw(raw: &GenericError) -> Self {
        Self {
            error_code: raw.error_code,
            major_opcode: raw.major_code,
            minor_opcode: raw.minor_code,
            resource_id: raw.resource_id,
            sequence: raw.full_sequence,
        }
    }
}

impl fmt::Display for XError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "X error {} on request {}.{} (resource {:#x}, sequence {})",
            self.error_code, self.major_opcode, self.minor_opcode, self.resource_id, self.sequence
        )
    }
}

impl std::error::Error for XError {}

/// What a request on a [`Connection`] can fail with.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Error {
    /// The connection is dead; see [`ConnectionError`].
    Connection(ConnectionError),
    /// The server refused the request; the connection is still usable.
    Protocol(XError),
    /// libxcb-randr could not be loaded; the text is the loader's.
    RandrLibrary(&'static str),
    /// The server does not have the RandR extension.
    RandrMissing,
    /// The server's RandR is older than the request needs.
    RandrTooOld {
        /// The version the server settled on.
        have: RandrVersion,
        /// The version the request was introduced in.
        need: RandrVersion,
    },
    /// An argument is longer than its field in the request can count.
    TooLong {
        /// Which argument.
        what: &'static str,
    },
    /// A reply's counts point outside the reply; the server is broken or
    /// hostile.
    MalformedReply {
        /// Which request's reply.
        request: &'static str,
    },
    /// The server did not answer within the
    /// [reply timeout](Connection::set_reply_timeout).
    ///
    /// The connection has given up on its replies: every later request
    /// returns this same error, naming the request that timed out, without
    /// being sent. Reconnect to go on.
    Timeout {
        /// The request that went unanswered.
        request: &'static str,
    },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Connection(error) => error.fmt(f),
            Self::Protocol(error) => error.fmt(f),
            Self::RandrLibrary(detail) => f.write_str(detail),
            Self::RandrMissing => f.write_str("the X server has no RandR extension"),
            Self::RandrTooOld { have, need } => {
                write!(f, "the X server has RandR {have}; this needs {need}")
            }
            Self::TooLong { what } => write!(f, "{what} is too long for its request"),
            Self::MalformedReply { request } => {
                write!(f, "the server's {request} reply is malformed")
            }
            Self::Timeout { request } => {
                write!(f, "the X server did not answer {request} in time")
            }
        }
    }
}

impl std::error::Error for Error {}

impl From<XError> for Error {
    fn from(error: XError) -> Self {
        Self::Protocol(error)
    }
}

impl From<ConnectionError> for Error {
    fn from(error: ConnectionError) -> Self {
        Self::Connection(error)
    }
}
