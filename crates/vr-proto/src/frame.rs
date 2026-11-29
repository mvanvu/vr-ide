//! Framing: `len: u32 LE` (body bytes) · `stream: u32 LE` · `kind: u8` · body.
//!
//! The header is checked in full ([`check_header`]) before a single body byte is read or
//! allocated, so a peer cannot make the receiver wait for or reserve more than one capped frame.

use std::io::{ErrorKind, Read};

use crate::ProtoError;
use crate::limits::{MAX_BODY, MAX_DATA};

pub const HEADER_LEN: usize = 9;

/// Frame kinds of the contract. There is no server→client request kind (SEC-R7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Kind {
    /// c→s, postcard `Request`; opens the stream.
    Req = 1,
    /// s→c, postcard `Result<Response, RpcError>`; closes the stream.
    Res = 2,
    /// s→c, postcard `Event` on an open stream.
    Evt = 3,
    /// Both ways, raw bytes (≤ [`MAX_DATA`]).
    Data = 4,
    /// Both ways, empty: end of Data in that direction.
    End = 5,
    /// c→s, empty.
    Cancel = 6,
    /// c→s, `u32 LE` more Data bytes the server may send.
    Credit = 7,
    /// c→s, `u64 LE`, stream 0.
    Ping = 8,
    /// s→c, the same `u64`, stream 0.
    Pong = 9,
    /// s→c, `u32 LE` more Data bytes the client may send on a PTY stream (PROTO 2).
    InputCredit = 10,
}

/// The side that sends a frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Client,
    Server,
}

impl Kind {
    pub fn from_u8(b: u8) -> Option<Kind> {
        Some(match b {
            1 => Kind::Req,
            2 => Kind::Res,
            3 => Kind::Evt,
            4 => Kind::Data,
            5 => Kind::End,
            6 => Kind::Cancel,
            7 => Kind::Credit,
            8 => Kind::Ping,
            9 => Kind::Pong,
            10 => Kind::InputCredit,
            _ => return None,
        })
    }

    pub fn as_u8(self) -> u8 {
        self as u8
    }

    /// Whether `side` may send this kind.
    pub fn sent_by(self, side: Side) -> bool {
        match self {
            Kind::Req | Kind::Cancel | Kind::Credit | Kind::Ping => side == Side::Client,
            Kind::Res | Kind::Evt | Kind::Pong | Kind::InputCredit => side == Side::Server,
            Kind::Data | Kind::End => true,
        }
    }
}

/// One frame whose header passed [`check_header`]; the body is not decoded yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub stream: u32,
    pub kind: Kind,
    pub body: Vec<u8>,
}

/// Every rule that can be decided from the header alone, for a frame sent by `from`.
pub fn check_header(from: Side, len: u32, stream: u32, kind: u8) -> Result<Kind, ProtoError> {
    if usize::try_from(len).map_or(true, |l| l > MAX_BODY) {
        return Err(ProtoError::Oversized {
            len: u64::from(len),
        });
    }
    let kind = Kind::from_u8(kind).ok_or(ProtoError::UnknownKind(kind))?;
    if !kind.sent_by(from) {
        return Err(ProtoError::WrongDirection(kind));
    }
    let len_ok = match kind {
        Kind::Req | Kind::Res | Kind::Evt => len > 0,
        Kind::Data => usize::try_from(len).is_ok_and(|l| l <= MAX_DATA),
        Kind::End | Kind::Cancel => len == 0,
        Kind::Credit | Kind::InputCredit => len == 4,
        Kind::Ping | Kind::Pong => len == 8,
    };
    if !len_ok {
        return Err(ProtoError::BadBody(kind));
    }
    // Stream 0 is the connection itself: only heartbeats live there, and they live nowhere else.
    let control = matches!(kind, Kind::Ping | Kind::Pong);
    if control != (stream == 0) {
        return Err(ProtoError::BadStream { kind, stream });
    }
    Ok(kind)
}

/// Appends one frame to `out` after the same checks a receiver applies. Nothing is written on error.
pub fn encode_frame(
    from: Side,
    stream: u32,
    kind: Kind,
    body: &[u8],
    out: &mut Vec<u8>,
) -> Result<(), ProtoError> {
    let len = u32::try_from(body.len()).map_err(|_| ProtoError::Oversized {
        len: body.len() as u64,
    })?;
    check_header(from, len, stream, kind.as_u8())?;
    out.reserve(HEADER_LEN + body.len());
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(&stream.to_le_bytes());
    out.push(kind.as_u8());
    out.extend_from_slice(body);
    Ok(())
}

fn parse_header(h: &[u8; HEADER_LEN]) -> (u32, u32, u8) {
    let [l0, l1, l2, l3, s0, s1, s2, s3, k] = *h;
    (
        u32::from_le_bytes([l0, l1, l2, l3]),
        u32::from_le_bytes([s0, s1, s2, s3]),
        k,
    )
}

/// Reads until `buf` is full or the reader ends; returns the bytes read.
fn read_full<R: Read + ?Sized>(r: &mut R, buf: &mut [u8]) -> Result<usize, ProtoError> {
    let mut got = 0;
    while let Some(rest) = buf.get_mut(got..) {
        if rest.is_empty() {
            break;
        }
        match r.read(rest) {
            Ok(0) => break,
            Ok(n) => got += n,
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) => return Err(ProtoError::Io(e.kind())),
        }
    }
    Ok(got)
}

/// Reads one frame sent by `from`. `Ok(None)` is a clean end of stream at a frame boundary.
pub fn read_frame<R: Read + ?Sized>(r: &mut R, from: Side) -> Result<Option<Frame>, ProtoError> {
    let mut h = [0u8; HEADER_LEN];
    match read_full(r, &mut h)? {
        0 => return Ok(None),
        HEADER_LEN => {}
        _ => return Err(ProtoError::Truncated),
    }
    let (len, stream, kind) = parse_header(&h);
    let kind = check_header(from, len, stream, kind)?;
    // `len` is at most MAX_BODY here.
    let mut body = vec![0u8; len as usize];
    if read_full(r, &mut body)? != body.len() {
        return Err(ProtoError::Truncated);
    }
    Ok(Some(Frame { stream, kind, body }))
}

/// Incremental decoder for non-blocking input. It holds at most one header and one capped body;
/// after an error it stays failed, because the stream position is lost.
#[derive(Debug)]
pub struct FrameDecoder {
    from: Side,
    head: [u8; HEADER_LEN],
    head_len: usize,
    pending: Option<(u32, Kind, usize)>,
    body: Vec<u8>,
    failed: Option<ProtoError>,
}

impl FrameDecoder {
    pub fn new(from: Side) -> Self {
        FrameDecoder {
            from,
            head: [0; HEADER_LEN],
            head_len: 0,
            pending: None,
            body: Vec::new(),
            failed: None,
        }
    }

    /// True between frames: an end of input here is clean, anywhere else it is [`ProtoError::Truncated`].
    pub fn is_idle(&self) -> bool {
        self.failed.is_none() && self.head_len == 0 && self.pending.is_none()
    }

    /// Consumes bytes from the front of `input` until one frame is complete (returned) or `input`
    /// is empty (`Ok(None)`). Call again with the rest to get further frames.
    pub fn feed(&mut self, input: &mut &[u8]) -> Result<Option<Frame>, ProtoError> {
        if let Some(e) = self.failed {
            return Err(e);
        }
        let r = self.step(input);
        if let Err(e) = r {
            self.failed = Some(e);
            self.body = Vec::new();
        }
        r
    }

    fn step(&mut self, input: &mut &[u8]) -> Result<Option<Frame>, ProtoError> {
        if self.pending.is_none() {
            let want = HEADER_LEN.saturating_sub(self.head_len);
            let take = want.min(input.len());
            let (now, rest) = input.split_at(take);
            if let Some(dst) = self.head.get_mut(self.head_len..self.head_len + take) {
                dst.copy_from_slice(now);
            }
            self.head_len += take;
            *input = rest;
            if self.head_len < HEADER_LEN {
                return Ok(None);
            }
            let (len, stream, kind) = parse_header(&self.head);
            let kind = check_header(self.from, len, stream, kind)?;
            let len = len as usize;
            self.body = Vec::with_capacity(len);
            self.pending = Some((stream, kind, len));
        }
        let Some((stream, kind, len)) = self.pending else {
            return Ok(None);
        };
        let take = len.saturating_sub(self.body.len()).min(input.len());
        let (now, rest) = input.split_at(take);
        self.body.extend_from_slice(now);
        *input = rest;
        if self.body.len() < len {
            return Ok(None);
        }
        self.pending = None;
        self.head_len = 0;
        Ok(Some(Frame {
            stream,
            kind,
            body: std::mem::take(&mut self.body),
        }))
    }
}
