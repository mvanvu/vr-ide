//! Launch handshake (SEC-R3, SEC-R5).
//!
//! The client writes `VRC1 <nonce>\n` as the first bytes on the helper's stdin (32 lowercase hex,
//! fresh per launch, never on a command line). The helper answers with the start marker
//! `\0VRS1 <nonce>\n` once; only bytes after it are frames. Everything the remote login shell prints
//! before it (MOTD, rc output, even fake frames or a marker with another nonce) is dropped by
//! [`MarkerScanner`], at most [`PRE_MARKER_MAX`] bytes.

use std::fmt;
use std::io::{ErrorKind, Read};

use crate::ProtoError;
use crate::limits::{PRE_MARKER_MAX, PRE_MARKER_TAIL};

const START_PREFIX: &[u8; 5] = b"VRC1 ";
const MARKER_PREFIX: &[u8; 6] = b"\0VRS1 ";
const HEX: &[u8; 16] = b"0123456789abcdef";

/// `VRC1 ` + 32 hex + `\n`.
pub const START_LINE_LEN: usize = 38;
/// `\0VRS1 ` + 32 hex + `\n`.
pub const MARKER_LEN: usize = 39;

/// 128-bit launch nonce. The client makes it from the OS random source; `Debug` never prints it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Nonce([u8; 16]);

impl Nonce {
    pub fn from_bytes(b: [u8; 16]) -> Self {
        Nonce(b)
    }

    pub fn as_bytes(&self) -> &[u8; 16] {
        &self.0
    }

    fn hex(&self) -> [u8; 32] {
        let mut out = [0u8; 32];
        for ([hi, lo], b) in out.as_chunks_mut::<2>().0.iter_mut().zip(self.0) {
            *hi = HEX.get(usize::from(b >> 4)).copied().unwrap_or(b'0');
            *lo = HEX.get(usize::from(b & 0xf)).copied().unwrap_or(b'0');
        }
        out
    }
}

impl fmt::Debug for Nonce {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Nonce(..)")
    }
}

fn hex_digit(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        _ => None,
    }
}

/// The client's first line on the helper's stdin.
pub fn start_line(n: &Nonce) -> Vec<u8> {
    let mut v = Vec::with_capacity(START_LINE_LEN);
    v.extend_from_slice(START_PREFIX);
    v.extend_from_slice(&n.hex());
    v.push(b'\n');
    v
}

/// Parses exactly one start line: prefix, 32 lowercase hex digits, `\n`, nothing else.
pub fn parse_start_line(line: &[u8]) -> Result<Nonce, ProtoError> {
    let bad = ProtoError::BadStartLine;
    let rest = line.strip_prefix(START_PREFIX.as_slice()).ok_or(bad)?;
    let hex = rest.strip_suffix(b"\n").ok_or(bad)?;
    if hex.len() != 32 {
        return Err(bad);
    }
    let mut out = [0u8; 16];
    for (dst, [hi, lo]) in out.iter_mut().zip(hex.as_chunks::<2>().0) {
        *dst = (hex_digit(*hi).ok_or(bad)? << 4) | hex_digit(*lo).ok_or(bad)?;
    }
    Ok(Nonce(out))
}

/// Helper side: reads exactly the start line, never a byte of the frames after it.
pub fn read_start_line<R: Read + ?Sized>(r: &mut R) -> Result<Nonce, ProtoError> {
    let mut line = [0u8; START_LINE_LEN];
    r.read_exact(&mut line).map_err(|e| match e.kind() {
        ErrorKind::UnexpectedEof => ProtoError::Truncated,
        k => ProtoError::Io(k),
    })?;
    parse_start_line(&line)
}

/// The helper's start marker for this launch.
pub fn start_marker(n: &Nonce) -> Vec<u8> {
    let mut v = Vec::with_capacity(MARKER_LEN);
    v.extend_from_slice(MARKER_PREFIX);
    v.extend_from_slice(&n.hex());
    v.push(b'\n');
    v
}

/// Result of feeding the scanner.
#[derive(Debug, PartialEq, Eq)]
pub enum Scan<'a> {
    /// The marker has not been seen yet; feed more.
    More,
    /// The marker was seen; these are the bytes of the chunk after it (frames).
    Found(&'a [u8]),
}

/// Client side: drops bytes until the start marker of this launch's nonce. Holds at most
/// `MARKER_LEN - 1` bytes of a possible partial marker plus the [`PRE_MARKER_TAIL`] tail.
/// The 15 s deadline belongs to the caller.
#[derive(Debug)]
pub struct MarkerScanner {
    needle: Vec<u8>,
    carry: Vec<u8>,
    dropped: u64,
    tail: Vec<u8>,
    found: bool,
}

impl MarkerScanner {
    pub fn new(n: &Nonce) -> Self {
        MarkerScanner {
            needle: start_marker(n),
            carry: Vec::new(),
            dropped: 0,
            tail: Vec::new(),
            found: false,
        }
    }

    /// Bytes dropped so far (before the marker).
    pub fn dropped(&self) -> u64 {
        self.dropped
    }

    /// The last dropped bytes, raw; the caller sanitizes them before showing (SEC-R10).
    pub fn tail(&self) -> &[u8] {
        &self.tail
    }

    fn drop_bytes(&mut self, b: &[u8]) {
        self.dropped = self.dropped.saturating_add(b.len() as u64);
        let keep = b.len().min(PRE_MARKER_TAIL);
        let b = b.get(b.len() - keep..).unwrap_or_default();
        let total = self.tail.len() + b.len();
        if total > PRE_MARKER_TAIL {
            self.tail
                .drain(..(total - PRE_MARKER_TAIL).min(self.tail.len()));
        }
        self.tail.extend_from_slice(b);
    }

    fn over_limit(&self) -> bool {
        self.dropped > PRE_MARKER_MAX as u64
    }

    pub fn feed<'a>(&mut self, chunk: &'a [u8]) -> Result<Scan<'a>, ProtoError> {
        if self.found {
            return Ok(Scan::Found(chunk));
        }
        // Search the held partial marker plus only as much of the chunk as can still hold a
        // marker that starts within the allowed noise.
        let budget = (PRE_MARKER_MAX as u64).saturating_sub(self.dropped) as usize;
        let span = budget
            .saturating_add(self.needle.len())
            .saturating_sub(self.carry.len());
        let window = chunk.get(..span.min(chunk.len())).unwrap_or(chunk);
        let mut buf = std::mem::take(&mut self.carry);
        buf.extend_from_slice(window);
        let hit = buf
            .windows(self.needle.len())
            .position(|w| w == self.needle.as_slice());
        match hit {
            Some(at) => {
                let (noise, _) = buf.split_at(at);
                self.drop_bytes(noise);
                if self.over_limit() {
                    return Err(ProtoError::StartGarbage);
                }
                self.found = true;
                // The marker always ends inside this chunk: the carry is shorter than the marker.
                let end_in_chunk =
                    (at + self.needle.len()).saturating_sub(buf.len() - window.len());
                Ok(Scan::Found(chunk.get(end_in_chunk..).unwrap_or_default()))
            }
            None => {
                let keep = buf.len().min(self.needle.len() - 1);
                let (noise, carry) = buf.split_at(buf.len() - keep);
                self.drop_bytes(noise);
                self.carry = carry.to_vec();
                let unseen = chunk.len() - window.len();
                self.dropped = self.dropped.saturating_add(unseen as u64);
                if self.over_limit() || unseen > 0 {
                    return Err(ProtoError::StartGarbage);
                }
                Ok(Scan::More)
            }
        }
    }
}
