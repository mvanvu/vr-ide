//! Wire protocol between vr-ide and the `vr-server` helper: frames, messages, limits, start marker.
//!
//! Both peers treat the other as untrusted (SEC-R6, SEC-R7): every decoder here is bounded before
//! it allocates, never panics, and turns any malformed input into a [`ProtoError`], after which the
//! side that saw it closes the connection. Errors carry kinds and field names only, never peer
//! bytes, so they are safe to show and log (AC-R22, SEC-R26).
//!
//! Layout: [`marker`] (launch handshake), [`frame`] (framing and per-kind header rules),
//! [`msg`] (the typed contract), [`limits`] (every size cap and the field-bound table).

#![forbid(unsafe_code)]
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::unreachable,
    clippy::todo,
    clippy::unimplemented
)]

pub mod frame;
pub mod limits;
pub mod marker;
pub mod msg;

/// Protocol number sent in `Hello` and `Welcome`; both must match exactly, so a pair from
/// different versions is refused at the hello instead of misreading frames.
/// 2: PTY input is paced by `InputCredit` (s→c) frames.
/// 3: the agent-only `Which`/`Found` pair and `Program::Agent` are gone; `RpcError::Retired` holds the
/// old `NoTool` tag so the version refusal keeps its PROTO 2 bytes.
pub const PROTO: u16 = 3;

/// Any violation of the wire contract. The connection that produced it must be closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ProtoError {
    #[error("frame body of {len} bytes is over the limit")]
    Oversized { len: u64 },
    #[error("unknown frame kind {0}")]
    UnknownKind(u8),
    #[error("frame kind {0:?} is not allowed in this direction")]
    WrongDirection(frame::Kind),
    #[error("frame kind {0:?} has a body of the wrong size")]
    BadBody(frame::Kind),
    #[error("frame kind {kind:?} is not allowed on stream {stream}")]
    BadStream { kind: frame::Kind, stream: u32 },
    #[error("the connection ended inside a frame")]
    Truncated,
    #[error("message body could not be decoded")]
    Decode,
    #[error("message could not be encoded")]
    Encode,
    #[error("message body has trailing bytes")]
    Trailing,
    #[error("field {0} is out of bounds")]
    Bound(&'static str),
    #[error("malformed start line")]
    BadStartLine,
    #[error("the remote shell printed too much before the helper started")]
    StartGarbage,
    #[error("i/o error: {0:?}")]
    Io(std::io::ErrorKind),
}
