//! Helper-side caps and timings. Wire caps come from `vr_proto::limits`; these bound what the
//! helper itself holds per connection (SEC-R6, SEC-R29).

use std::time::Duration;

pub use vr_proto::limits::{MAX_DATA, MAX_FILE, MAX_PTYS, MAX_STREAMS};

/// Wait after a drop before the children are cleaned up (D32, SEC-R20).
pub const GRACE: Duration = Duration::from_secs(60);
/// No client frame for this long counts as a drop (SEC-R20).
pub const SILENCE: Duration = Duration::from_secs(30);
/// Queued interactive bytes (answers, events, pongs, PTY output). More means the client stopped
/// reading; the connection is then treated as dropped instead of growing without bound.
pub const INTERACTIVE_QUEUE_MAX: usize = 8 * 1024 * 1024;
/// Queued bulk bytes (file data, listings, search batches). Producers wait above this.
pub const BULK_QUEUE_MAX: usize = 1024 * 1024;
/// PTY input bytes queued for one stream's handler: the client's whole input credit, which a
/// client within its credit never goes past however it splits its bytes into frames. Frames take
/// no room of their own (Data is joined into one byte queue, Credit into one sum); more bytes end
/// that stream with `Busy` (plan P-12). Write uploads use the rules below instead.
pub const INBOX_BYTES: usize = vr_proto::limits::INITIAL_PTY_INPUT_CREDIT as usize;
/// Bytes of declared `Write.size` that the open Write streams of one connection may reserve
/// together. A Write reserves its size when it opens and gives it back when its handler returns,
/// so queued upload data stays bounded however slow the disk is; a Write that does not fit is
/// answered `Busy` at once (four saves of `MAX_FILE` fit side by side).
pub const INPUT_BUDGET: usize = 64 * 1024 * 1024;
/// Write uploads may use frames down to this average size: a Write takes at most
/// `size / WRITE_MIN_CHUNK + 2` frames (Data and End). More frames end that stream with `Busy`,
/// which bounds the per-frame overhead of tiny frames.
pub const WRITE_MIN_CHUNK: u64 = 1024;
/// Ranges of skipped stream ids remembered so a frame for one is a protocol error. Ids rise, so the
/// oldest range is forgotten first; a frame for a forgotten id is then ignored like a late frame.
pub const MAX_GAPS: usize = 1024;
/// Decoded client frames waiting for the connection loop (each ≤ 256 KiB).
pub const READER_QUEUE: usize = 16;
/// Opt-in log file size before it rotates once (SEC-R26).
pub const LOG_MAX: u64 = 1024 * 1024;
/// How long the end of a connection waits for running saves before the helper exits: a save cut
/// before End removes its temp file, one past End completes its rename (SEC-R14). A save stuck on
/// a hung disk or a held folder lock is left behind after this; its temp is swept by the next
/// save of the same file.
pub const WRITE_WAIT: Duration = Duration::from_secs(10);
/// How long `Shutdown` and a refused Hello wait for the last answer to be written.
pub const FLUSH_WAIT: Duration = Duration::from_secs(5);

/// `VR_SERVER_GRACE_MS` may only shorten the grace (real-process tests); anything else is ignored.
pub fn grace_from_env(value: Option<&str>) -> Duration {
    value
        .and_then(|v| v.trim().parse::<u64>().ok())
        .map(Duration::from_millis)
        .filter(|d| *d < GRACE)
        .unwrap_or(GRACE)
}
