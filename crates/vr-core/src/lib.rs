//! Text, selection, transactions, history and document I/O (UI-free).
//!
//! Offsets: the core works in char offsets (ropey is char-indexed), cursor motions step over
//! grapheme clusters, and screen columns are display widths (`display_col`).

pub mod document;
pub mod edit_ops;
// Retired (S12): a switch the vr-ide guard harness still names; S13a deletes it.
#[doc(hidden)]
pub mod fence;
pub mod history;
pub mod motion;
pub mod place;
pub mod safe_replace;
pub mod selection;
#[cfg(any(test, feature = "test-util"))]
pub mod testutil;
pub mod text;
pub mod transaction;
pub mod watch;

pub use document::{
    BINARY_SNIFF_LEN, Backing, DiskStamp, DiskState, DiskVersion, DocError, Document, Encoding,
    LineEnding, OwnWrites, Saved, create_temp, is_save_temp,
};
pub use history::{Clock, EditKind, History, ManualClock, SystemClock};
pub use place::{At, LocalPath, PlaceId};
pub use ropey;
pub use selection::{Pos, Range, Selection};
pub use text::{Buffer, BufferOptions, display_col};
pub use transaction::{Change, Transaction};
pub use watch::{DEBOUNCE, FsEvent, WatchError, Watcher};
